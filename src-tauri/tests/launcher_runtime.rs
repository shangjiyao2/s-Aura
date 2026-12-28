//! 独立真实窗口测试目标：只包含被测启动器/窗口代码，不接管用户桌面。

#[path = "../src/config/store.rs"]
pub(crate) mod config_store;
#[path = "../src/shell/icon.rs"]
pub(crate) mod shell_icon;
#[path = "../src/shell/image_proxy.rs"]
pub(crate) mod image_proxy;
#[path = "../src/shell/enumerate.rs"]
pub(crate) mod enumerate;
#[path = "../src/config/models.rs"]
pub(crate) mod config_models;
#[path = "../src/config/topology.rs"]
pub(crate) mod topology;

pub(crate) use config_models::{Layout, MonitorLayout};
pub(crate) use shell_icon as icon;

mod shell {
    pub(crate) use crate::shell_icon as icon;
}

mod config {
    pub(crate) use crate::config_store as store;
    pub(crate) use crate::config_models::*;
    pub struct AppDirs {
        pub config: std::path::PathBuf,
        pub cache: std::path::PathBuf,
        pub logs: std::path::PathBuf,
    }
    // 配置只落盘到隔离 fixture，不加载桌面布局与原生引擎。
    pub struct ConfigState {
        pub settings: parking_lot::Mutex<Settings>,
        pub rules: parking_lot::Mutex<Vec<Rule>>,
        directory: std::path::PathBuf,
    }
    impl ConfigState {
        pub fn load(dirs: &AppDirs) -> Self {
            Self { settings: parking_lot::Mutex::new(store::load_or(
                &dirs.config.join("settings.json"), Settings::default,
            )), rules: parking_lot::Mutex::new(store::load_or(
                &dirs.config.join("rules.json"), default_rules,
            )), directory: dirs.config.clone() }
        }
        pub fn save_settings(&self, settings: Settings) -> Result<(), String> {
            store::atomic_save(&self.directory.join("settings.json"), &settings)?;
            *self.settings.lock() = settings;
            Ok(())
        }
        pub fn save_rules(&self, rules: Vec<Rule>) -> Result<(), String> {
            store::atomic_save(&self.directory.join("rules.json"), &rules)?;
            *self.rules.lock() = rules;
            Ok(())
        }
    }
}

mod commands {
    use tauri::{AppHandle, Emitter, Manager, State};
    use crate::config::{ConfigState, Settings, Rule};

    #[tauri::command]
    pub fn load_settings(state: tauri::State<crate::config::ConfigState>) -> crate::config::Settings {
        state.settings.lock().clone()
    }

    #[tauri::command]
    pub fn save_settings(app: AppHandle, state: State<ConfigState>, settings: Settings) -> Result<(), String> {
        if !matches!(settings.theme_preset.as_str(), "system" | "light" | "dark" | "black" | "colorful") {
            return Err("不支持的主题".into());
        }
        let previous = state.settings.lock().clone();
        let search_changed = previous.search_enabled != settings.search_enabled;
        if search_changed {
            app.state::<crate::search_window::SearchHotkeyState>().set_enabled(settings.search_enabled)?;
        }
        if let Err(error) = state.save_settings(settings.clone()) {
            if search_changed { let _ = app.state::<crate::search_window::SearchHotkeyState>().set_enabled(previous.search_enabled); }
            return Err(error);
        }
        if search_changed && !settings.search_enabled {
            if let Some(window) = app.get_webview_window("search") { let _ = window.close(); }
        }
        app.emit("settings-changed", settings).map_err(|error| error.to_string())
    }

    #[tauri::command]
    pub fn load_rules(state: State<ConfigState>) -> Vec<Rule> { state.rules.lock().clone() }

    #[tauri::command]
    pub fn save_rules(app: AppHandle, state: State<ConfigState>, rules: Vec<Rule>) -> Result<(), String> {
        state.save_rules(rules.clone())?;
        app.emit("rules-changed", rules).map_err(|error| error.to_string())
    }

    #[tauri::command]
    pub fn restore_default_rules(app: AppHandle, state: State<ConfigState>) -> Result<Vec<Rule>, String> {
        let rules = crate::config::default_rules();
        save_rules(app, state, rules.clone())?;
        Ok(rules)
    }

    #[tauri::command]
    pub fn get_app_version() -> &'static str { env!("CARGO_PKG_VERSION") }

    #[tauri::command]
    pub async fn open_settings(app: AppHandle, section: Option<String>) -> Result<(), String> {
        crate::settings_window::open(app, section.unwrap_or_else(|| "general".into())).await
    }
}

#[path = "../src/settings_window.rs"]
mod settings_window;
#[path = "../src/launcher/mod.rs"]
mod launcher;
#[path = "../src/search_window.rs"]
mod search_window;
#[path = "../src/search_preferences.rs"]
mod search_preferences;
#[path = "../src/everything/mod.rs"]
mod everything;
#[path = "../src/launcher_runtime_tests.rs"]
mod runtime_tests;
