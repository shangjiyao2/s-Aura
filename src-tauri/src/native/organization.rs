//! 只改变普通栅栏归属的整理计划。预览、执行和撤销均检查当前基线。
use super::model::Model;
use crate::config::{DesktopItem, Layout, MonitorLayout, Rule};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizationGroup {
    pub monitor: String,
    pub fence_id: String,
    pub title: String,
    pub item_ids: Vec<String>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizationPlan {
    pub id: String,
    pub baseline: String,
    pub groups: Vec<OrganizationGroup>,
    pub unassigned: Vec<String>,
    pub total: usize,
    pub changes: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizationOutcome {
    pub operation_id: String,
    pub assigned: usize,
    pub groups: usize,
    pub can_undo: bool,
}

struct Prepared {
    plan: OrganizationPlan,
    baseline: Vec<u8>,
    model: Model,
}
struct Undo {
    id: String,
    baseline: Vec<u8>,
    model: Model,
}
#[derive(Default)]
pub(super) struct Workspace {
    preview: Option<Prepared>,
    undo: Option<Undo>,
}

pub(super) fn layout(model: &Model) -> Layout {
    Layout {
        version: 1,
        monitors: model
            .monitors
            .iter()
            .map(|(fp, fences)| {
                (
                    fp.clone(),
                    MonitorLayout {
                        fences: fences.clone(),
                    },
                )
            })
            .collect(),
        unassigned_fence_id: model.unassigned_id.clone(),
        ..Layout::default()
    }
}

fn revision(model: &Model, items: &HashMap<String, DesktopItem>, rules: &[Rule]) -> Vec<u8> {
    let mut ordered: Vec<_> = items.values().collect();
    ordered.sort_by(|a, b| a.id.cmp(&b.id));
    // JSON 对象键排序，HashMap 的迭代次序不影响基线；内部保留全文，不依赖哈希授权。
    let value = serde_json::to_value((
        layout(model),
        ordered,
        rules,
        model.auto_arrange,
        &model.primary_fp,
        &model.lang,
    ))
    .expect("serialize organization baseline");
    serde_json::to_vec(&value).expect("serialize organization revision")
}

impl Workspace {
    pub fn preview(
        &mut self,
        model: &Model,
        items: &HashMap<String, DesktopItem>,
        rules: &[Rule],
    ) -> OrganizationPlan {
        let baseline = revision(model, items, rules);
        let mut candidate = model.clone();
        candidate.arrange_all(items, rules);
        let mut groups: Vec<_> = candidate
            .monitors
            .iter()
            .flat_map(|(monitor, fences)| {
                fences
                    .iter()
                    .filter(|f| f.portal_path.is_none())
                    .map(|f| OrganizationGroup {
                        monitor: monitor.clone(),
                        fence_id: f.id.clone(),
                        title: f.title.clone(),
                        item_ids: f.items.clone(),
                    })
            })
            .collect();
        groups.sort_by(|a, b| a.monitor.cmp(&b.monitor).then(a.fence_id.cmp(&b.fence_id)));
        let owners = |m: &Model| -> HashMap<String, (String, usize)> {
            m.monitors
                .values()
                .flat_map(|fs| fs.iter())
                .filter(|f| f.portal_path.is_none())
                .flat_map(|f| {
                    f.items
                        .iter()
                        .enumerate()
                        .map(|(index, id)| (id.clone(), (f.id.clone(), index)))
                })
                .collect()
        };
        let before = owners(model);
        let after = owners(&candidate);
        let mut unassigned: Vec<_> = items
            .keys()
            .filter(|id| !after.contains_key(*id))
            .cloned()
            .collect();
        unassigned.sort();
        let plan = OrganizationPlan {
            id: uuid::Uuid::new_v4().to_string(),
            baseline: uuid::Uuid::new_v4().to_string(),
            changes: items
                .keys()
                .filter(|id| before.get(*id) != after.get(*id))
                .count(),
            groups,
            unassigned,
            total: items.len(),
        };
        self.preview = Some(Prepared {
            plan: plan.clone(),
            baseline,
            model: candidate,
        });
        plan
    }

    pub fn apply(
        &mut self,
        id: &str,
        excluded: &[String],
        model: &mut Model,
        items: &HashMap<String, DesktopItem>,
        rules: &[Rule],
        mut persist: impl FnMut(&Model) -> Result<(), String>,
    ) -> Result<OrganizationOutcome, String> {
        let prepared = self
            .preview
            .as_ref()
            .filter(|p| p.plan.id == id)
            .ok_or("Organization preview expired; refresh the preview")?;
        if prepared.baseline != revision(model, items, rules) {
            return Err("Layout or files changed; refresh the organization preview".into());
        }
        let excluded: std::collections::HashSet<_> = excluded.iter().collect();
        let planned: std::collections::HashSet<_> = prepared
            .plan
            .groups
            .iter()
            .flat_map(|g| g.item_ids.iter())
            .collect();
        if !excluded.is_subset(&planned) {
            return Err("Excluded item is not part of this preview".into());
        }
        let mut candidate = prepared.model.clone();
        for fences in candidate.monitors.values_mut() {
            for fence in fences.iter_mut().filter(|f| f.portal_path.is_none()) {
                fence.items.retain(|id| !excluded.contains(id));
            }
        }
        for (fp, fences) in &model.monitors {
            for original in fences.iter().filter(|f| f.portal_path.is_none()) {
                if let Some(target) = candidate
                    .monitors
                    .get_mut(fp)
                    .and_then(|fs| fs.iter_mut().find(|f| f.id == original.id))
                {
                    for (index, id) in original
                        .items
                        .iter()
                        .enumerate()
                        .filter(|(_, id)| excluded.contains(id))
                    {
                        target
                            .items
                            .insert(index.min(target.items.len()), id.clone());
                    }
                }
            }
        }
        for (fp, fences) in &mut candidate.monitors {
            fences.retain(|f| {
                !f.items.is_empty()
                    || f.portal_path.is_some()
                    || candidate.unassigned_id.as_ref() == Some(&f.id)
                    || model
                        .monitors
                        .get(fp)
                        .is_some_and(|original| original.iter().any(|old| old.id == f.id))
            });
        }
        persist(&candidate)?;
        let operation_id = uuid::Uuid::new_v4().to_string();
        let outcome = OrganizationOutcome {
            operation_id: operation_id.clone(),
            assigned: prepared.plan.total - prepared.plan.unassigned.len() - excluded.len(),
            groups: prepared
                .plan
                .groups
                .iter()
                .filter(|g| g.item_ids.iter().any(|id| !excluded.contains(id)))
                .count(),
            can_undo: true,
        };
        let previous = std::mem::replace(model, candidate);
        self.undo = Some(Undo {
            id: operation_id,
            baseline: revision(model, items, rules),
            model: previous,
        });
        self.preview = None;
        Ok(outcome)
    }

    pub fn undo(
        &mut self,
        id: &str,
        model: &mut Model,
        items: &HashMap<String, DesktopItem>,
        rules: &[Rule],
        mut persist: impl FnMut(&Model) -> Result<(), String>,
    ) -> Result<(), String> {
        let undo = self
            .undo
            .as_ref()
            .filter(|u| u.id == id)
            .ok_or("Organization undo is no longer available")?;
        if undo.baseline != revision(model, items, rules) {
            return Err("Layout or files changed; undo would overwrite newer changes".into());
        }
        persist(&undo.model)?;
        *model = undo.model.clone();
        self.undo = None;
        self.preview = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Model, HashMap<String, DesktopItem>, Vec<Rule>) {
        let items = HashMap::from([(
            "note.txt".into(),
            DesktopItem {
                id: "note.txt".into(),
                kind: "file".into(),
                ext: "txt".into(),
                ..Default::default()
            },
        )]);
        let rules = crate::config::default_rules();
        let model = Model::init(
            &Layout::default(),
            &["screen".into()],
            "screen",
            (1000., 800.),
            &items,
            &rules,
            "zh-CN",
        );
        (model, items, rules)
    }
    #[test]
    fn preview_is_read_only_and_failed_save_preserves_model() {
        let (mut model, items, rules) = fixture();
        let before = revision(&model, &items, &rules);
        let mut work = Workspace::default();
        let plan = work.preview(&model, &items, &rules);
        assert_eq!(before, revision(&model, &items, &rules));
        assert!(work
            .apply(&plan.id, &[], &mut model, &items, &rules, |_| Err(
                "disk full".into()
            ))
            .is_err());
        assert_eq!(before, revision(&model, &items, &rules));
    }
    #[test]
    fn undo_rejects_newer_edit_and_never_moves_files() {
        let (mut model, items, rules) = fixture();
        let mut work = Workspace::default();
        let plan = work.preview(&model, &items, &rules);
        let outcome = work
            .apply(&plan.id, &[], &mut model, &items, &rules, |_| Ok(()))
            .unwrap();
        model.monitors.get_mut("screen").unwrap()[0].title = "new title".into();
        assert!(work
            .undo(
                &outcome.operation_id,
                &mut model,
                &items,
                &rules,
                |_| Ok(())
            )
            .is_err());
        assert_eq!(model.monitors["screen"][0].title, "new title");
    }
    #[test]
    fn apply_and_undo_round_trip_exact_layout() {
        let (mut model, items, rules) = fixture();
        let before = revision(&model, &items, &rules);
        let mut work = Workspace::default();
        let plan = work.preview(&model, &items, &rules);
        let outcome = work
            .apply(&plan.id, &[], &mut model, &items, &rules, |_| Ok(()))
            .unwrap();
        work.undo(
            &outcome.operation_id,
            &mut model,
            &items,
            &rules,
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(before, revision(&model, &items, &rules));
    }
    #[test]
    fn excluded_item_keeps_free_desktop_ownership() {
        let (mut model, items, rules) = fixture();
        model.release_items(&["note.txt".into()]);
        let mut work = Workspace::default();
        let plan = work.preview(&model, &items, &rules);
        assert!(plan.changes > 0);
        let outcome = work
            .apply(
                &plan.id,
                &["note.txt".into()],
                &mut model,
                &items,
                &rules,
                |_| Ok(()),
            )
            .unwrap();
        assert!(!model.is_assigned("note.txt"));
        assert_eq!(outcome.assigned, 0);
    }
    #[test]
    fn changed_files_reject_preview_before_persistence() {
        let (mut model, mut items, rules) = fixture();
        let mut work = Workspace::default();
        let plan = work.preview(&model, &items, &rules);
        items.get_mut("note.txt").unwrap().version = "updated".into();
        assert!(work
            .apply(&plan.id, &[], &mut model, &items, &rules, |_| panic!(
                "stale plan must not save"
            ))
            .is_err());
    }
}
