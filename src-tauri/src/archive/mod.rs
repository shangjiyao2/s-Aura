//! 独立的物理归档；预览不写文件，执行与恢复只操作持久化身份记录。
pub(crate) mod identity;
use crate::config::{store, AppDirs, DesktopItem, Rule};
use identity::Stamp;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveNotice {
    pub path: String,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivePlanItem {
    pub id: String,
    pub source: String,
    pub destination: String,
    pub name: String,
    pub kind: String,
    pub bytes: u64,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivePlan {
    pub id: String,
    pub root: String,
    pub items: Vec<ArchivePlanItem>,
    pub retained: Vec<ArchiveNotice>,
    pub total_bytes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveHistoryItem {
    pub source: String,
    pub destination: String,
    pub name: String,
    pub status: String,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveHistoryEntry {
    pub id: String,
    pub root: String,
    pub created_at: u64,
    pub state: String,
    pub items: Vec<ArchiveHistoryItem>,
    pub error: Option<String>,
    pub can_undo: bool,
    pub can_recover: bool,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveProgress {
    pub operation_id: String,
    pub completed: usize,
    pub total: usize,
    pub phase: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Receipt {
    source: Stamp,
    destination: Option<Stamp>,
    parent: Stamp,
    #[serde(default)]
    target_parent: Option<Stamp>,
}
#[derive(Clone, Serialize, Deserialize)]
struct StoredEntry {
    entry: ArchiveHistoryEntry,
    root_identity: Stamp,
    receipts: Vec<Receipt>,
}
#[derive(Default, Serialize, Deserialize)]
struct Database {
    version: u32,
    entries: Vec<StoredEntry>,
}
struct Prepared {
    plan: ArchivePlan,
    root_identity: Stamp,
    stamps: Vec<Stamp>,
    parents: Vec<Stamp>,
    created: Instant,
}
#[derive(Default)]
struct State {
    database: Option<Database>,
    preview: Option<Prepared>,
    directory: Option<Stamp>,
    persisted: Option<JournalRevision>,
}
#[derive(Clone, PartialEq, Eq)]
struct JournalRevision {
    primary: Option<Stamp>,
    backup: Option<Stamp>,
}
pub struct ArchiveState {
    path: PathBuf,
    state: Mutex<State>,
    busy: AtomicBool,
}
struct Operation<'a>(&'a AtomicBool);
impl Drop for Operation<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
fn category(item: &DesktopItem, rules: &[Rule]) -> String {
    let rule = rules.iter().find(|rule| {
        rule.enabled
            && if rule.match_folders {
                item.kind == "folder"
            } else {
                !item.ext.is_empty()
                    && rule
                        .exts
                        .iter()
                        .any(|ext| ext.eq_ignore_ascii_case(&item.ext))
            }
    });
    let name = rule
        .map(|r| {
            r.target_fence
                .strip_prefix("@category:")
                .unwrap_or(&r.target_fence)
        })
        .unwrap_or("other");
    let clean: String = name
        .chars()
        .filter(|c| !c.is_control() && !r#"<>:\/?*"|"#.contains(*c))
        .take(64)
        .collect();
    let clean = clean.trim().trim_matches('.');
    if clean.is_empty()
        || matches!(
            clean.to_uppercase().as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
    {
        "other".into()
    } else {
        clean.into()
    }
}

impl ArchiveState {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            path: dirs.config.join("physical-archive.json"),
            state: Mutex::new(State::default()),
            busy: AtomicBool::new(false),
        }
    }
    fn enter(&self) -> Result<Operation<'_>, String> {
        self.busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "A physical archive operation is already running")?;
        Ok(Operation(&self.busy))
    }
    fn load(&self, state: &mut State) -> Result<(), String> {
        let _directory = self.pin_config(state)?;
        let revision = self.journal_revision()?;
        if state.database.is_some() {
            if state.persisted.as_ref() != Some(&revision) {
                return Err(
                    "Archive journal changed outside this session; restart to reload its history"
                        .into(),
                );
            }
            return Ok(());
        }
        let read = |p: &Path| -> Result<Database, String> {
            let bytes = std::fs::read(p).map_err(|e| e.to_string())?;
            if bytes.len() > 128 * 1024 * 1024 {
                return Err("Archive journal exceeds the size limit".into());
            }
            serde_json::from_slice(&bytes).map_err(|e| e.to_string())
        };
        let mut db = if revision.primary.is_some() {
            read(&self.path).or_else(|_| read(&self.path.with_extension("json.bak")))?
        } else if revision.backup.is_some() {
            read(&self.path.with_extension("json.bak"))?
        } else {
            Database {
                version: 1,
                entries: Vec::new(),
            }
        };
        if db.version != 1
            || db.entries.len() > 32
            || db
                .entries
                .iter()
                .any(|e| e.entry.items.len() != e.receipts.len() || e.entry.items.len() > 200)
        {
            return Err("Unsupported or malformed physical archive journal".into());
        }
        for e in &mut db.entries {
            for (item, receipt) in e.entry.items.iter_mut().zip(&e.receipts) {
                if item.status == "completed" && receipt.destination.is_none() {
                    item.status = "uncertain".into();
                }
            }
            if matches!(e.entry.state.as_str(), "running" | "restoring") {
                e.entry.state = "interrupted".into();
                e.entry.can_recover = true;
            } else {
                finish(e);
            }
        }
        if revision != self.journal_revision()? {
            return Err("Archive journal changed while reading; retry history loading".into());
        }
        state.database = Some(db);
        state.persisted = Some(revision);
        Ok(())
    }
    fn pin_config(&self, state: &mut State) -> Result<(PathBuf, Vec<std::fs::File>), String> {
        let path = self
            .path
            .parent()
            .ok_or("Archive configuration directory missing")?;
        let expected = match state.directory.as_ref() {
            Some(expected) => expected.clone(),
            None => identity::capture_object(path).map_err(|error| {
                format!(
                    "Archive configuration directory unavailable; history was retained: {error}"
                )
            })?,
        };
        let pinned=identity::pin_verified_directory(path,&expected).map_err(|error|format!("Archive configuration directory unavailable or replaced; history was retained: {error}"))?;
        state.directory.get_or_insert(expected);
        Ok(pinned)
    }
    fn journal_revision(&self) -> Result<JournalRevision, String> {
        let stat = |path: &Path| -> Result<Option<Stamp>, String> {
            if path
                .try_exists()
                .map_err(|e| format!("Cannot inspect archive journal: {e}"))?
            {
                Ok(Some(identity::capture_object(path)?))
            } else {
                Ok(None)
            }
        };
        Ok(JournalRevision {
            primary: stat(&self.path)?,
            backup: stat(&self.path.with_extension("json.bak"))?,
        })
    }
    fn save(&self, state: &mut State) -> Result<(), String> {
        let _directory = self.pin_config(state)?;
        if state.persisted.as_ref() != Some(&self.journal_revision()?) {
            return Err(
                "Archive journal changed before saving; history was not overwritten".into(),
            );
        }
        store::atomic_save(
            &self.path,
            state
                .database
                .as_ref()
                .ok_or("Archive journal is not loaded")?,
        )?;
        state.persisted = Some(self.journal_revision()?);
        Ok(())
    }
    pub fn history(&self) -> Result<Vec<ArchiveHistoryEntry>, String> {
        let mut state = self
            .state
            .try_lock()
            .ok_or("Physical archive is busy; wait for completion")?;
        self.load(&mut state)?;
        Ok(state
            .database
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .rev()
            .map(|e| e.entry.clone())
            .collect())
    }
    pub fn preview(
        &self,
        root: &Path,
        items: &[DesktopItem],
        rules: &[Rule],
        desktop_roots: &[PathBuf],
    ) -> Result<ArchivePlan, String> {
        let _busy = self.enter()?;
        let root = identity::canonical_directory(root)?;
        if desktop_roots
            .iter()
            .any(|d| identity::under(&root, d) || identity::under(d, &root))
        {
            return Err("Choose an archive folder outside the desktop and its ancestors".into());
        }
        let root_identity = identity::capture_object(&root)?;
        let mut planned = Vec::new();
        let mut stamps = Vec::new();
        let mut parents = Vec::new();
        let mut retained = Vec::new();
        let mut reserved = HashSet::new();
        for item in items {
            if item.kind == "virtual" {
                retained.push(ArchiveNotice {
                    path: item.path.clone(),
                    reason: "System desktop items cannot be physically archived".into(),
                });
                continue;
            }
            let result = (|| {
                let source = identity::normalized(Path::new(&item.path))?;
                if !source.parent().is_some_and(|parent| {
                    desktop_roots
                        .iter()
                        .any(|d| identity::equal_path(d, parent))
                }) {
                    return Err("Only direct desktop entries are eligible".into());
                }
                if identity::under(&root, &source) {
                    return Err("Archive destination is inside the source directory".into());
                }
                if planned.len() >= 200 {
                    return Err("Preview is limited to 200 desktop entries".into());
                }
                let stamp = identity::capture(&source)?;
                if !identity::same_volume(&source, &root)? {
                    return Err(
                        "Cross-volume archive is unavailable; choose a folder on this file's drive"
                            .into(),
                    );
                }
                let parent = root.join(category(item, rules));
                if parent.exists() {
                    identity::canonical_directory(&parent)?;
                }
                let name = source.file_name().ok_or("Source filename missing")?;
                let destination = parent.join(name);
                let key = path_text(&destination).to_lowercase();
                if destination.exists() || !reserved.insert(key) {
                    return Err(
                        "Destination name already exists; the source will stay in place".into(),
                    );
                }
                let parent_identity =
                    identity::capture_object(source.parent().ok_or("Source parent missing")?)?;
                let bytes = stamp.bytes();
                Ok((
                    ArchivePlanItem {
                        id: item.id.clone(),
                        source: path_text(&source),
                        destination: path_text(&destination),
                        name: item.display_name.clone(),
                        kind: if stamp.object.directory {
                            "folder"
                        } else {
                            "file"
                        }
                        .into(),
                        bytes,
                    },
                    stamp,
                    parent_identity,
                ))
            })();
            match result {
                Ok((p, s, parent)) => {
                    planned.push(p);
                    stamps.push(s);
                    parents.push(parent);
                }
                Err(reason) => retained.push(ArchiveNotice {
                    path: item.path.clone(),
                    reason,
                }),
            }
        }
        let plan = ArchivePlan {
            id: uuid::Uuid::new_v4().to_string(),
            root: path_text(&root),
            total_bytes: planned.iter().map(|p| p.bytes).sum(),
            items: planned,
            retained,
        };
        let mut state = self.state.lock();
        self.load(&mut state)?;
        state.preview = Some(Prepared {
            plan: plan.clone(),
            root_identity,
            stamps,
            parents,
            created: Instant::now(),
        });
        Ok(plan)
    }
    pub fn execute(
        &self,
        plan_id: &str,
        excluded: &[String],
        progress: impl Fn(ArchiveProgress),
    ) -> Result<ArchiveHistoryEntry, String> {
        let _busy = self.enter()?;
        let mut state = self.state.lock();
        self.load(&mut state)?;
        let preview = state
            .preview
            .as_ref()
            .filter(|p| p.plan.id == plan_id)
            .ok_or("Physical archive preview expired; generate a new preview")?;
        if preview.created.elapsed().as_secs() > 600 {
            return Err("Physical archive preview expired; generate a new preview".into());
        }
        let excluded: HashSet<_> = excluded.iter().collect();
        let available: HashSet<_> = preview.plan.items.iter().map(|p| &p.id).collect();
        if !excluded.is_subset(&available) {
            return Err("Excluded items are not part of this archive preview".into());
        }
        let root = PathBuf::from(&preview.plan.root);
        let (root, _pins) = identity::pin_verified_directory(&root, &preview.root_identity)?;
        if !preview
            .root_identity
            .same_object(&identity::capture_object(&root)?)
        {
            return Err("Archive folder was replaced; generate a new preview".into());
        }
        let mut items = Vec::new();
        let mut receipts = Vec::new();
        for ((p, stamp), original_parent) in preview
            .plan
            .items
            .iter()
            .zip(&preview.stamps)
            .zip(&preview.parents)
            .filter(|((p, _), _)| !excluded.contains(&p.id))
        {
            if !identity::verify(Path::new(&p.source), stamp)? {
                return Err(
                    "A source changed after preview; generate a new archive preview".into(),
                );
            }
            if Path::new(&p.destination).exists() {
                return Err("A destination appeared after preview; generate a new preview".into());
            }
            let parent = identity::capture_object(
                Path::new(&p.source)
                    .parent()
                    .ok_or("Source parent missing")?,
            )?;
            if !original_parent.same_object(&parent) {
                return Err(
                    "Desktop source folder changed since preview; generate a new preview".into(),
                );
            }
            items.push(ArchiveHistoryItem {
                source: p.source.clone(),
                destination: p.destination.clone(),
                name: p.name.clone(),
                status: "planned".into(),
                error: None,
            });
            receipts.push(Receipt {
                source: stamp.clone(),
                destination: None,
                parent,
                target_parent: None,
            });
        }
        if items.is_empty() {
            return Err("Select at least one eligible item to archive".into());
        }
        let root_identity = preview.root_identity.clone();
        let id = uuid::Uuid::new_v4().to_string();
        let db = state.database.as_mut().unwrap();
        if db.entries.len() >= 32 {
            if let Some(old) = db
                .entries
                .iter()
                .position(|e| !e.entry.can_undo && !e.entry.can_recover)
            {
                db.entries.remove(old);
            } else {
                return Err(
                    "Archive history is full; undo previous entries before starting a new archive"
                        .into(),
                );
            }
        }
        if db.entries.iter().any(|e| e.entry.can_recover) {
            return Err(
                "Resolve interrupted physical archive entries before starting another archive"
                    .into(),
            );
        }
        db.entries.push(StoredEntry {
            entry: ArchiveHistoryEntry {
                id: id.clone(),
                root: path_text(&root),
                created_at: now(),
                state: "running".into(),
                items,
                error: None,
                can_undo: false,
                can_recover: true,
            },
            root_identity,
            receipts,
        });
        state.preview = None;
        self.save(&mut state)?;
        let index = state.database.as_ref().unwrap().entries.len() - 1;
        let total = state.database.as_ref().unwrap().entries[index]
            .entry
            .items
            .len();
        for item_index in 0..total {
            progress(ArchiveProgress {
                operation_id: id.clone(),
                completed: item_index,
                total,
                phase: "moving".into(),
            });
            let (source, dest, stamp, source_parent) = {
                let e = &state.database.as_ref().unwrap().entries[index];
                (
                    PathBuf::from(&e.entry.items[item_index].source),
                    PathBuf::from(&e.entry.items[item_index].destination),
                    e.receipts[item_index].source.clone(),
                    e.receipts[item_index].parent.clone(),
                )
            };
            let result = (|| {
                let parent = dest.parent().ok_or("Destination parent missing")?;
                if !identity::under(parent, &root) {
                    return Err("Archive destination escaped the selected root".into());
                }
                if !parent.exists() {
                    std::fs::create_dir(parent).map_err(|e| e.to_string())?;
                }
                let _parent_pins = identity::pin_directory(parent)?;
                let target_parent = identity::capture_object(parent)?;
                state.database.as_mut().unwrap().entries[index].receipts[item_index]
                    .target_parent = Some(target_parent.clone());
                state.database.as_mut().unwrap().entries[index].entry.items[item_index].status =
                    "moving".into();
                self.save(&mut state)?;
                identity::move_checked(&source, &dest, &stamp, &source_parent, &target_parent)
            })();
            let e = &mut state.database.as_mut().unwrap().entries[index];
            let item = &mut e.entry.items[item_index];
            match result {
                Ok(receipt) => {
                    item.status = "completed".into();
                    e.receipts[item_index].destination = Some(receipt);
                }
                Err(error) => {
                    item.status = if !source.exists() {
                        "uncertain"
                    } else {
                        "failed"
                    }
                    .into();
                    item.error = Some(error);
                }
            }
            if let Err(error) = self.save(&mut state) {
                return Err(format!(
                    "Archive journal could not record completion; stop and use recovery: {error}"
                ));
            }
        }
        finish(&mut state.database.as_mut().unwrap().entries[index]);
        self.save(&mut state)?;
        progress(ArchiveProgress {
            operation_id: id,
            completed: total,
            total,
            phase: "completed".into(),
        });
        Ok(state.database.as_ref().unwrap().entries[index]
            .entry
            .clone())
    }
    pub fn recover(&self, id: &str) -> Result<ArchiveHistoryEntry, String> {
        let _busy = self.enter()?;
        let mut state = self.state.lock();
        self.load(&mut state)?;
        let e = state
            .database
            .as_mut()
            .unwrap()
            .entries
            .iter_mut()
            .find(|e| e.entry.id == id)
            .ok_or("Archive history entry not found")?;
        validate_entry(e)?;
        for (item, receipt) in e.entry.items.iter_mut().zip(&mut e.receipts) {
            match item.status.as_str() {
                "moving" | "uncertain" => {
                    if !Path::new(&item.source).exists()
                        && identity::verify(Path::new(&item.destination), &receipt.source)
                            .unwrap_or(false)
                    {
                        item.status = "completed".into();
                        receipt.destination = Some(receipt.source.clone());
                        item.error = None;
                    } else if identity::verify(Path::new(&item.source), &receipt.source)
                        .unwrap_or(false)
                    {
                        item.status = "failed".into();
                        item.error = Some("Move did not complete; original source retained".into());
                    } else {
                        item.status = "uncertain".into();
                        item.error = Some(
                            "Cannot verify the recorded object; files were left untouched".into(),
                        );
                    }
                }
                "restoring" => {
                    let expected = receipt.destination.as_ref().unwrap_or(&receipt.source);
                    if !Path::new(&item.destination).exists()
                        && identity::verify(Path::new(&item.source), expected).unwrap_or(false)
                    {
                        item.status = "restored".into();
                        item.error = None;
                    } else if identity::verify(Path::new(&item.destination), expected)
                        .unwrap_or(false)
                    {
                        item.status = "completed".into();
                        item.error =
                            Some("Restore did not complete; archived file retained".into());
                    } else {
                        item.status = "uncertain".into();
                        item.error = Some(
                            "Cannot verify interrupted restore; files were left untouched".into(),
                        );
                    }
                }
                "planned" => {
                    item.status = "failed".into();
                    item.error = Some("Item was not moved before interruption".into());
                }
                _ => {}
            }
        }
        finish(e);
        let result = e.entry.clone();
        self.save(&mut state)?;
        Ok(result)
    }
    pub fn undo(
        &self,
        id: &str,
        progress: impl Fn(ArchiveProgress),
    ) -> Result<ArchiveHistoryEntry, String> {
        let _busy = self.enter()?;
        let mut state = self.state.lock();
        self.load(&mut state)?;
        let index = state
            .database
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .position(|e| e.entry.id == id)
            .ok_or("Archive entry not found")?;
        validate_entry(&state.database.as_ref().unwrap().entries[index])?;
        let e = &state.database.as_ref().unwrap().entries[index];
        let _root_pins =
            identity::pin_verified_directory(Path::new(&e.entry.root), &e.root_identity)?;
        let total = state.database.as_ref().unwrap().entries[index]
            .entry
            .items
            .len();
        state.database.as_mut().unwrap().entries[index].entry.state = "restoring".into();
        self.save(&mut state)?;
        for item_index in 0..total {
            let e = &state.database.as_ref().unwrap().entries[index];
            let item = &e.entry.items[item_index];
            if item.status != "completed" {
                continue;
            }
            let source = PathBuf::from(&item.source);
            let destination = PathBuf::from(&item.destination);
            let expected = e.receipts[item_index]
                .destination
                .clone()
                .ok_or("Archived item has no verified completion receipt")?;
            let original_parent = e.receipts[item_index].parent.clone();
            let archived_parent = e.receipts[item_index].target_parent.clone();
            progress(ArchiveProgress {
                operation_id: id.into(),
                completed: item_index,
                total,
                phase: "restoring".into(),
            });
            let result = (|| {
                if source.exists() {
                    return Err("Original path is occupied; archived file was left in place".into());
                }
                if !state.database.as_ref().unwrap().entries[index].receipts[item_index]
                    .parent
                    .same_object(&identity::capture_object(
                        source.parent().ok_or("Original parent missing")?,
                    )?)
                {
                    return Err("Original folder was replaced; restore refused".into());
                }
                if !identity::verify(&destination, &expected)? {
                    return Err("Archived object was changed or replaced; restore refused".into());
                }
                let archived_parent = match archived_parent.as_ref() {
                    Some(parent) => parent.clone(),
                    None => identity::capture_object(
                        destination.parent().ok_or("Archived parent missing")?,
                    )?,
                };
                state.database.as_mut().unwrap().entries[index].entry.items[item_index].status =
                    "restoring".into();
                self.save(&mut state)?;
                identity::move_checked(
                    &destination,
                    &source,
                    &expected,
                    &archived_parent,
                    &original_parent,
                )
            })();
            let item = &mut state.database.as_mut().unwrap().entries[index].entry.items[item_index];
            match result {
                Ok(_) => {
                    item.status = "restored".into();
                    item.error = None;
                }
                Err(error) => {
                    item.status = if destination.exists() {
                        "completed"
                    } else {
                        "restoring"
                    }
                    .into();
                    item.error = Some(error);
                }
            }
            self.save(&mut state)?;
        }
        finish(&mut state.database.as_mut().unwrap().entries[index]);
        self.save(&mut state)?;
        progress(ArchiveProgress {
            operation_id: id.into(),
            completed: total,
            total,
            phase: "completed".into(),
        });
        Ok(state.database.as_ref().unwrap().entries[index]
            .entry
            .clone())
    }
}
fn finish(e: &mut StoredEntry) {
    e.entry.can_undo = e.entry.items.iter().any(|i| i.status == "completed");
    e.entry.can_recover = e
        .entry
        .items
        .iter()
        .any(|i| matches!(i.status.as_str(), "moving" | "restoring" | "uncertain"));
    e.entry.state = if e.entry.can_recover {
        "interrupted"
    } else if e
        .entry
        .items
        .iter()
        .all(|i| matches!(i.status.as_str(), "restored" | "failed"))
        && e.entry.items.iter().any(|i| i.status == "restored")
    {
        "restored"
    } else if e
        .entry
        .items
        .iter()
        .any(|i| i.status == "failed" || i.error.is_some())
    {
        "partial"
    } else {
        "completed"
    }
    .into();
    e.entry.error = e.entry.items.iter().find_map(|i| i.error.clone());
}
fn validate_entry(e: &StoredEntry) -> Result<(), String> {
    if e.entry.items.len() != e.receipts.len() {
        return Err("Archive receipt count mismatch".into());
    }
    let root = identity::normalized(Path::new(&e.entry.root))?;
    if !e
        .root_identity
        .same_object(&identity::capture_object(&root)?)
    {
        return Err("Archive root changed; recovery cannot claim its files".into());
    }
    for item in &e.entry.items {
        let dest = identity::normalized(Path::new(&item.destination))?;
        let source = identity::normalized(Path::new(&item.source))?;
        if !identity::under(&dest, &root)
            || identity::equal_path(&dest, &root)
            || identity::under(&source, &root)
            || identity::under(&root, &source)
        {
            return Err("Invalid archive journal paths".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temporarily_missing_config_does_not_cache_empty_history_or_overwrite_receipts() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let first = f.item("first.txt");
        let plan = f.preview(&state, &[first]);
        let archived = state.execute(&plan.id, &[], |_| {}).unwrap();
        drop(state);
        let hidden = f.base.join("config-offline");
        std::fs::rename(&f.dirs.config, &hidden).unwrap();
        let reopened = ArchiveState::new(&f.dirs);
        assert!(reopened.history().is_err());
        std::fs::rename(&hidden, &f.dirs.config).unwrap();
        assert_eq!(reopened.history().unwrap()[0].id, archived.id);
        let second = f.item("second.txt");
        let plan = f.preview(&reopened, &[second]);
        reopened.execute(&plan.id, &[], |_| {}).unwrap();
        assert!(reopened
            .history()
            .unwrap()
            .iter()
            .any(|e| e.id == archived.id));
        drop(reopened);
        assert!(ArchiveState::new(&f.dirs)
            .history()
            .unwrap()
            .iter()
            .any(|e| e.id == archived.id));
    }
    #[test]
    fn external_journal_change_is_not_overwritten_by_cached_state() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        assert!(state.history().unwrap().is_empty());
        let external = br#"{"version":1,"entries":[],"external":true}"#;
        std::fs::write(&state.path, external).unwrap();
        assert!(state.history().is_err());
        let item = f.item("a.txt");
        assert!(state
            .preview(
                &f.root,
                &[item.clone()],
                &crate::config::default_rules(),
                &[f.desktop.clone()]
            )
            .is_err());
        assert!(Path::new(&item.path).exists());
        assert_eq!(std::fs::read(&state.path).unwrap(), external);
    }
    #[test]
    fn replaced_config_directory_is_not_used_by_cached_state() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        state.history().unwrap();
        std::fs::rename(&f.dirs.config, f.base.join("old-config")).unwrap();
        std::fs::create_dir(&f.dirs.config).unwrap();
        assert!(state.history().is_err());
        assert!(!state.path.exists());
    }
    #[test]
    fn interruption_during_restore_is_reconciled_without_replaying_move() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        let plan = f.preview(&state, &[item.clone()]);
        let result = state.execute(&plan.id, &[], |_| {}).unwrap();
        state.undo(&result.id, |_| {}).unwrap();
        {
            let mut s = state.state.lock();
            let e = &mut s.database.as_mut().unwrap().entries[0];
            e.entry.state = "restoring".into();
            e.entry.items[0].status = "restoring".into();
            state.save(&mut s).unwrap();
        }
        drop(state);
        let restarted = ArchiveState::new(&f.dirs);
        let recovered = restarted.recover(&result.id).unwrap();
        assert_eq!(recovered.items[0].status, "restored");
        assert!(!recovered.can_undo);
        assert!(Path::new(&item.path).exists());
    }
    #[test]
    fn original_parent_replacement_prevents_restore() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        let plan = f.preview(&state, &[item.clone()]);
        let result = state.execute(&plan.id, &[], |_| {}).unwrap();
        std::fs::rename(&f.desktop, f.base.join("original-desktop")).unwrap();
        std::fs::create_dir(&f.desktop).unwrap();
        let restored = state.undo(&result.id, |_| {}).unwrap();
        assert!(restored.items[0].error.is_some());
        assert!(!Path::new(&item.path).exists());
        assert!(Path::new(&result.items[0].destination).exists());
    }
    #[test]
    fn corrupt_journal_does_not_authorize_any_move() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        std::fs::write(&state.path, "{broken").unwrap();
        assert!(state.history().is_err());
        assert!(Path::new(&item.path).exists());
    }
    #[test]
    fn corrupt_primary_recovers_last_verified_backup() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        let plan = f.preview(&state, &[item.clone()]);
        let result = state.execute(&plan.id, &[], |_| {}).unwrap();
        std::fs::write(&state.path, "{broken").unwrap();
        drop(state);
        let restarted = ArchiveState::new(&f.dirs);
        let history = restarted.history().unwrap();
        assert_eq!(history[0].id, result.id);
        assert!(history[0].can_recover);
        let recovered = restarted.recover(&result.id).unwrap();
        assert_eq!(recovered.items[0].status, "completed");
    }
    struct Fixture {
        base: PathBuf,
        desktop: PathBuf,
        root: PathBuf,
        dirs: AppDirs,
    }
    impl Fixture {
        fn new() -> Self {
            let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join(".smoke-test")
                .join(format!("physical-archive-{}", uuid::Uuid::new_v4()));
            let desktop = base.join("Desktop");
            let root = base.join("Archive");
            let dirs = AppDirs {
                config: base.join("config"),
                cache: base.join("cache"),
                logs: base.join("logs"),
            };
            for p in [&desktop, &root, &dirs.config] {
                std::fs::create_dir_all(p).unwrap();
            }
            Self {
                base,
                desktop,
                root,
                dirs,
            }
        }
        fn item(&self, name: &str) -> DesktopItem {
            let path = self.desktop.join(name);
            std::fs::write(&path, name).unwrap();
            DesktopItem {
                id: path_text(&path),
                path: path_text(&path),
                display_name: name.into(),
                kind: "file".into(),
                ext: "txt".into(),
                ..DesktopItem::default()
            }
        }
        fn preview(&self, state: &ArchiveState, items: &[DesktopItem]) -> ArchivePlan {
            state
                .preview(
                    &self.root,
                    items,
                    &crate::config::default_rules(),
                    &[self.desktop.clone()],
                )
                .unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }
    #[test]
    fn preview_does_not_create_archive_or_change_source() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        let plan = f.preview(&state, &[item.clone()]);
        assert_eq!(plan.items.len(), 1);
        assert!(Path::new(&item.path).exists());
        assert!(!Path::new(&plan.items[0].destination).exists());
        assert!(!state.path.exists());
    }
    #[test]
    fn execute_and_undo_survive_restart() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        let plan = f.preview(&state, &[item.clone()]);
        let result = state.execute(&plan.id, &[], |_| {}).unwrap();
        assert_eq!(result.items[0].status, "completed");
        assert!(!Path::new(&item.path).exists());
        drop(state);
        let restored = ArchiveState::new(&f.dirs).undo(&result.id, |_| {}).unwrap();
        assert_eq!(restored.items[0].status, "restored");
        assert!(Path::new(&item.path).exists());
    }
    #[test]
    fn replaced_archive_is_never_moved_by_undo() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        let plan = f.preview(&state, &[item.clone()]);
        let result = state.execute(&plan.id, &[], |_| {}).unwrap();
        let dest = PathBuf::from(&result.items[0].destination);
        std::fs::rename(&dest, f.root.join("keep-original")).unwrap();
        std::fs::write(&dest, "foreign").unwrap();
        let undone = state.undo(&result.id, |_| {}).unwrap();
        assert_eq!(undone.items[0].status, "completed");
        assert!(undone.items[0].error.is_some());
        assert_eq!(std::fs::read_to_string(dest).unwrap(), "foreign");
        assert!(!Path::new(&item.path).exists());
    }
    #[test]
    fn original_path_collision_does_not_overwrite_new_file() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        let plan = f.preview(&state, &[item.clone()]);
        let result = state.execute(&plan.id, &[], |_| {}).unwrap();
        std::fs::write(&item.path, "new desktop file").unwrap();
        let undone = state.undo(&result.id, |_| {}).unwrap();
        assert!(undone.items[0].error.is_some());
        assert_eq!(
            std::fs::read_to_string(&item.path).unwrap(),
            "new desktop file"
        );
        assert!(Path::new(&result.items[0].destination).exists());
    }
    #[test]
    fn changed_source_rejects_before_journal_or_move() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        let plan = f.preview(&state, &[item.clone()]);
        std::fs::write(&item.path, "edited content").unwrap();
        assert!(state.execute(&plan.id, &[], |_| {}).is_err());
        assert!(Path::new(&item.path).exists());
        assert!(!Path::new(&plan.items[0].destination).exists());
    }
    #[test]
    fn partial_batch_records_completed_items_and_keeps_failed_source() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let a = f.item("a.txt");
        let b = f.item("b.txt");
        let plan = f.preview(&state, &[a.clone(), b.clone()]);
        let result = state
            .execute(&plan.id, &[], |p| {
                if p.completed == 1 && p.phase == "moving" {
                    std::fs::write(&b.path, "changed during operation").unwrap();
                }
            })
            .unwrap();
        assert_eq!(result.items[0].status, "completed");
        assert_eq!(result.items[1].status, "failed");
        assert!(Path::new(&b.path).exists());
        assert!(result.can_undo);
    }
    #[test]
    fn crash_after_move_is_reconciled_using_source_identity() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        let plan = f.preview(&state, &[item.clone()]);
        let result = state.execute(&plan.id, &[], |_| {}).unwrap();
        {
            let mut s = state.state.lock();
            let e = &mut s.database.as_mut().unwrap().entries[0];
            e.entry.state = "running".into();
            e.entry.items[0].status = "moving".into();
            e.receipts[0].destination = None;
            state.save(&mut s).unwrap();
        }
        drop(state);
        let restarted = ArchiveState::new(&f.dirs);
        assert!(restarted.history().unwrap()[0].can_recover);
        let recovered = restarted.recover(&result.id).unwrap();
        assert_eq!(recovered.items[0].status, "completed");
        assert!(recovered.can_undo);
        assert!(!Path::new(&item.path).exists());
    }
    #[test]
    fn unverifiable_interruption_does_not_touch_foreign_files() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        let plan = f.preview(&state, &[item.clone()]);
        let result = state.execute(&plan.id, &[], |_| {}).unwrap();
        let dest = PathBuf::from(&result.items[0].destination);
        std::fs::rename(&dest, f.root.join("keep")).unwrap();
        std::fs::write(&dest, "foreign").unwrap();
        {
            let mut s = state.state.lock();
            let e = &mut s.database.as_mut().unwrap().entries[0];
            e.entry.items[0].status = "moving".into();
            e.receipts[0].destination = None;
            state.save(&mut s).unwrap();
        }
        let recovered = state.recover(&result.id).unwrap();
        assert_eq!(recovered.items[0].status, "uncertain");
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "foreign");
    }
    #[test]
    fn journal_failure_leaves_source_untouched() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let item = f.item("a.txt");
        let plan = f.preview(&state, &[item.clone()]);
        std::fs::create_dir(&state.path).unwrap();
        assert!(state.execute(&plan.id, &[], |_| {}).is_err());
        assert!(Path::new(&item.path).exists());
    }
    #[test]
    fn excluded_items_keep_physical_source() {
        let f = Fixture::new();
        let state = ArchiveState::new(&f.dirs);
        let a = f.item("a.txt");
        let b = f.item("b.txt");
        let plan = f.preview(&state, &[a.clone(), b.clone()]);
        let result = state.execute(&plan.id, &[b.id], |_| {}).unwrap();
        assert_eq!(result.items.len(), 1);
        assert!(Path::new(&b.path).exists());
    }
}
