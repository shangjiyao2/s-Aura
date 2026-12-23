//! 与前端 `src/ipc/types.ts` 一一对应的数据模型（序列化统一 camelCase）。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub version: u32,
    pub language: String, // "zh-CN" | "en-US" | "system"
    pub autostart: bool,
    /// 功能独立开关；旧配置保持两个功能可用。
    #[serde(default = "default_true")]
    pub desktop_enabled: bool,
    #[serde(default = "default_true")]
    pub search_enabled: bool,
    /// 自动整理：新安装默认关闭；旧配置缺少此字段时保持原有开启行为。
    #[serde(default = "default_true")]
    pub auto_arrange: bool,
    pub manage_system_icons: bool,
    pub style: String, // "acrylic" | "solid"
    pub opacity: f32,
    pub theme_mode: String, // "dark" | "light" | "system"
    #[serde(default = "default_theme_preset")]
    pub theme_preset: String, // "system" | "light" | "dark" | "black" | "colorful"
    pub icon_size: String,  // "small" | "medium" | "large"
    pub snap_grid: bool,
    pub reduced_motion: bool,
    pub onboarded: bool,
    /// v1.1 贴边收纳：拖到屏幕边缘自动收起为细条，悬停滑出
    #[serde(default = "default_true")]
    pub edge_dock: bool,
    /// v1.1.1 贴边收纳默认方式："slide"（QQ 式细条）| "drawer"（抽屉式标题条）
    #[serde(default = "default_dock_style")]
    pub dock_style: String,
    /// v1.1 检查更新：version.json 地址（空 = 未配置，跳过自动检查）
    #[serde(default)]
    pub update_url: String,
    /// v1.1 检查更新：启动时静默检查（24h 节流，需求 P1-4/R5）
    #[serde(default = "default_true")]
    pub auto_check_update: bool,
    /// v1.1 检查更新：用户选择忽略的版本号
    #[serde(default)]
    pub ignored_update_version: String,
    /// v1.1 检查更新：上次自动检查时间（unix 秒）
    #[serde(default)]
    pub last_update_check: u64,
}

pub fn default_true() -> bool {
    true
}

pub fn default_dock_style() -> String {
    "slide".into()
}

pub fn default_theme_preset() -> String {
    "system".into()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            language: "system".into(),
            autostart: true,
            desktop_enabled: true,
            search_enabled: true,
            auto_arrange: false,
            manage_system_icons: true,
            style: "acrylic".into(),
            opacity: 0.42,
            theme_mode: "system".into(),
            theme_preset: default_theme_preset(),
            icon_size: "medium".into(),
            snap_grid: true,
            reduced_motion: false,
            onboarded: false,
            edge_dock: true,
            dock_style: default_dock_style(),
            update_url: String::new(),
            auto_check_update: true,
            ignored_update_version: String::new(),
            last_update_check: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub exts: Vec<String>,
    pub match_folders: bool,
    /// 目标栅栏。默认规则使用 "@category:<key>" 令牌，由前端解析为本地化标题（T4-1）。
    pub target_fence: String,
    pub enabled: bool,
}

/// 默认分类规则集（需求 P0-3），有序、首条命中生效。
pub fn default_rules() -> Vec<Rule> {
    let mk = |name: &str, exts: &[&str], folders: bool| Rule {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.into(),
        exts: exts.iter().map(|s| s.to_string()).collect(),
        match_folders: folders,
        target_fence: format!("@category:{name}"),
        enabled: true,
    };
    vec![
        mk("apps", &["lnk", "exe", "url"], false),
        mk(
            "documents",
            &["txt", "md", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv"],
            false,
        ),
        mk(
            "pictures",
            &["png", "jpg", "jpeg", "gif", "bmp", "webp", "svg", "ico"],
            false,
        ),
        mk(
            "videos",
            &["mp4", "mkv", "avi", "mov", "wmv", "flv", "webm"],
            false,
        ),
        mk("archives", &["zip", "rar", "7z", "tar", "gz"], false),
        mk("folders", &[], true),
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Anchor {
    pub x_pct: f64,
    pub y_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FenceSize {
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FenceConfig {
    pub id: String,
    pub title: String,
    pub anchor: Anchor,
    pub size: FenceSize,
    pub collapsed: bool,
    pub items: Vec<String>,
    /// 视图模式："icons"（图标网格，默认）| "tiles"（平铺列表）
    #[serde(default = "default_view_mode")]
    pub view_mode: String,
    /// v1.1 贴边收纳："left" | "right" | "top"；None = 未贴边
    #[serde(default)]
    pub dock: Option<String>,
    /// v1.1.1 单栏收纳方式覆盖："slide" | "drawer"；None = 跟随全局设置
    #[serde(default)]
    pub dock_style: Option<String>,
    /// v1.2 文件夹传送门：映射的目标文件夹绝对路径；Some = 传送门栏（items 恒空，内容派生自文件夹）
    #[serde(default)]
    pub portal_path: Option<String>,
    /// v1.2 传送门排序："name" | "mtime" | "type" | "size"；None = name（文件夹恒前）
    #[serde(default)]
    pub portal_sort: Option<String>,
}

/// v1.2 单个传送门栏的条目数上限（固定值，需求 FP-6）。
pub const PORTAL_MAX_ITEMS: usize = 500;

pub fn default_view_mode() -> String {
    "icons".into()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorLayout {
    pub fences: Vec<FenceConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    pub version: u32,
    pub monitors: HashMap<String, MonitorLayout>,
    pub unassigned_fence_id: Option<String>,
    #[serde(default)]
    pub topology:super::topology::TopologyState,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            version: 1,
            monitors: HashMap::new(),
            unassigned_fence_id: None,
            topology:super::topology::TopologyState::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopItem {
    pub id: String,
    pub kind: String, // "file" | "folder" | "lnk" | "virtual"
    pub path: String,
    pub display_name: String,
    pub ext: String,
    pub is_broken: bool,
    /// 显示元数据；未知值保持 None，不作为文件操作权限凭据。
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub modified: Option<u64>,
    /// 图标缓存版本；不能用它授权覆盖、删除或撤销。
    #[serde(default)]
    pub version: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub id: String,
    pub fingerprint: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub is_primary: bool,
}

#[cfg(test)]
mod tests {
    use super::Settings;

    #[test]
    fn new_install_does_not_automatically_organize_desktop() {
        assert!(!Settings::default().auto_arrange);
    }

    #[test]
    fn legacy_settings_keep_automatic_organization_enabled() {
        let legacy = serde_json::json!({
            "version": 1,
            "language": "zh-CN",
            "autostart": false,
            "manageSystemIcons": true,
            "style": "solid",
            "opacity": 0.6,
            "themeMode": "dark",
            "iconSize": "medium",
            "snapGrid": true,
            "reducedMotion": false,
            "onboarded": true
        });
        let settings: Settings = serde_json::from_value(legacy).unwrap();
        assert!(settings.auto_arrange);
        assert_eq!(settings.language, "zh-CN");
        assert!(!settings.autostart);
        assert!(settings.desktop_enabled);
        assert!(settings.search_enabled);
        assert_eq!(settings.theme_preset, "system");
        assert_eq!(settings.theme_mode, "dark");
    }

    #[test]
    fn disabled_automatic_organization_survives_settings_roundtrip() {
        let settings = Settings { onboarded: true, ..Default::default() };
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved["autoArrange"], false);
        assert!(saved.get("auto_arrange").is_none());
        let loaded: Settings = serde_json::from_value(saved).unwrap();
        assert!(!loaded.auto_arrange);
        assert!(loaded.onboarded);
    }

    #[test]
    fn feature_switches_are_independent_and_persistent() {
        for desktop_enabled in [false, true] {
            for search_enabled in [false, true] {
                let settings = Settings { desktop_enabled, search_enabled, theme_preset: "black".into(), ..Default::default() };
                let saved = serde_json::to_value(&settings).unwrap();
                assert_eq!(saved["desktopEnabled"], desktop_enabled);
                assert_eq!(saved["searchEnabled"], search_enabled);
                let loaded: Settings = serde_json::from_value(saved).unwrap();
                assert_eq!(loaded.desktop_enabled, desktop_enabled);
                assert_eq!(loaded.search_enabled, search_enabled);
                assert_eq!(loaded.theme_preset, "black");
            }
        }
    }
}
