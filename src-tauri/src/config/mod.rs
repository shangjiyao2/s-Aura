mod layout_update;
mod models;
pub(crate) mod topology;
pub(crate) mod store;

pub use models::*;

use std::fs;
use std::path::PathBuf;

use parking_lot::Mutex;

/// 便携版目录解析（需求 R3）：优先 exe 同级目录，不可写时回退 %APPDATA%\s-Aura。
pub struct AppDirs {
    pub config: PathBuf,
    pub cache: PathBuf,
    pub logs: PathBuf,
}

impl AppDirs {
    pub fn resolve() -> Self {
        let base = Self::portable_base().unwrap_or_else(Self::appdata_base);
        let dirs = Self {
            config: base.join("config"),
            cache: base.join("cache"),
            logs: base.join("logs"),
        };
        for d in [&dirs.config, &dirs.cache, &dirs.logs] {
            let _ = fs::create_dir_all(d);
        }
        dirs
    }

    /// exe 同级目录可写则走便携模式。
    fn portable_base() -> Option<PathBuf> {
        let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
        let probe = exe_dir.join(".write-probe");
        match fs::write(&probe, b"") {
            Ok(()) => {
                let _ = fs::remove_file(&probe);
                Some(exe_dir)
            }
            Err(_) => None,
        }
    }

    fn appdata_base() -> PathBuf {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("s-Aura")
    }
}

/// 全部持久化状态（settings / rules / layout），内存权威副本 + 落盘。
pub struct ConfigState {
    settings_path: PathBuf,
    rules_path: PathBuf,
    layout_path: PathBuf,
    pub settings: Mutex<Settings>,
    pub rules: Mutex<Vec<Rule>>,
    pub layout: Mutex<Layout>,
}

impl ConfigState {
    pub fn load(dirs: &AppDirs) -> Self {
        let settings_path = dirs.config.join("settings.json");
        let rules_path = dirs.config.join("rules.json");
        let layout_path = dirs.config.join("layout.json");
        Self {
            settings: Mutex::new(store::load_or(&settings_path, Settings::default)),
            rules: Mutex::new(store::load_or(&rules_path, default_rules)),
            layout: Mutex::new(store::load_or(&layout_path, Layout::default)),
            settings_path,
            rules_path,
            layout_path,
        }
    }

    pub fn save_settings(&self, value: Settings) -> Result<(), String> {
        let mut settings = self.settings.lock();
        store::atomic_save(&self.settings_path, &value)?;
        *settings = value;
        Ok(())
    }

    pub fn save_rules(&self, value: Vec<Rule>) -> Result<(), String> {
        let mut rules = self.rules.lock();
        store::atomic_save(&self.rules_path, &value)?;
        *rules = value;
        Ok(())
    }

    pub fn save_layout(&self, mut value: Layout) -> Result<(), String> {
        let mut layout = self.layout.lock();
        // 旧前端没有拓扑字段，不能用其普通布局提交清掉新档案。
        if value.topology.profiles.is_empty() && !layout.topology.profiles.is_empty(){value.topology=layout.topology.clone();}
        store::atomic_save(&self.layout_path, &value)?;
        *layout = value;
        Ok(())
    }

    /// 一个原生布局提交包含所有在线分区，成功落盘后才发布权威状态。
    pub fn update_layout_checked(&self, update:impl FnOnce(&mut Layout)->Result<(),String>) -> Result<(),String> {
        let mut saved=self.layout.lock();
        let mut candidate=saved.clone();
        update(&mut candidate)?;
        store::atomic_save(&self.layout_path,&candidate)?;
        *saved=candidate;
        Ok(())
    }

    /// WebView 专用：在同一布局锁内拒绝跨屏重复认领、在线清退及陈旧默认 ID。
    pub fn save_webview_monitor_layout(
        &self, fingerprint: String, monitor: MonitorLayout,
        unassigned_fence_id: Option<String>, can_set_default: bool, retire: Vec<String>,
        online: &std::collections::HashSet<String>,
    ) -> Result<(), String> {
        layout_update::save(
            &self.layout,
            layout_update::MonitorUpdate { fingerprint, monitor, unassigned_id: unassigned_fence_id, can_set_default, retire },
            online,
            |layout| store::atomic_save(&self.layout_path, layout),
        )
    }

    /// 按显示器合并保存（多栅栏窗口并发写入时互不覆盖对方屏幕的布局）。
    /// `retire` 中的指纹分区被移除（显示器改名/断开后被主屏收养的旧分区）。
    pub fn save_monitor_layout(
        &self,
        fingerprint: String,
        monitor: MonitorLayout,
        unassigned_fence_id: Option<String>,
        retire: Vec<String>,
    ) -> Result<(), String> {
        let mut layout = self.layout.lock();
        let mut candidate = layout.clone();
        for fp in &retire {
            candidate.monitors.remove(fp);
        }
        candidate.monitors.insert(fingerprint, monitor);
        if unassigned_fence_id.is_some() {
            candidate.unassigned_fence_id = unassigned_fence_id;
        }
        store::atomic_save(&self.layout_path, &candidate)?;
        *layout = candidate;
        Ok(())
    }
}

#[cfg(test)]
mod persistence_tests {
    use super::*;

    #[test]
    fn failed_monitor_save_keeps_authoritative_layout() {
        let state = ConfigState {
            settings_path: PathBuf::new(), rules_path: PathBuf::new(),
            layout_path: std::env::temp_dir().join(format!("saura-missing-parent-{}", uuid::Uuid::new_v4())).join("layout.json"),
            settings: Mutex::new(Settings::default()), rules: Mutex::new(Vec::new()),
            layout: Mutex::new(Layout::default()),
        };
        state.layout.lock().monitors.insert("old".into(), MonitorLayout::default());
        assert!(state.save_monitor_layout("new".into(), MonitorLayout::default(),
            Some("new-default".into()), vec!["old".into()]).is_err());
        let layout = state.layout.lock();
        assert!(layout.monitors.contains_key("old"));
        assert!(!layout.monitors.contains_key("new"));
        assert!(layout.unassigned_fence_id.is_none());
    }
}
