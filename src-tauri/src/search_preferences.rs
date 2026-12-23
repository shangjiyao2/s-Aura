//! 搜索范围与最近记录仅保存在本机；同一锁内提交避免相互覆盖。
use crate::config::{store, AppDirs};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

pub fn default_shortcuts() -> BTreeMap<String, String> {
    [
        ("focus", "Ctrl+K"), ("focusAlternate", "Ctrl+L"),
        ("home", "Ctrl+1"), ("all", "Ctrl+2"), ("apps", "Ctrl+3"),
        ("folder", "Ctrl+4"), ("file", "Ctrl+5"), ("scope", "Ctrl+Alt+S"),
        ("refresh", "Ctrl+R"), ("reveal", "Ctrl+Enter"),
        ("previous", "Alt+ArrowLeft"), ("next", "Alt+ArrowRight"),
        ("down", "ArrowDown"), ("up", "ArrowUp"), ("left", "ArrowLeft"),
        ("right", "ArrowRight"), ("open", "Enter"), ("dismiss", "Escape"),
    ].into_iter().map(|(id, key)| (id.into(), key.into())).collect()
}
fn normalize_shortcut(value: &str) -> Result<String, String> {
    if value.is_empty() || value.len() > 80 { return Err("无效的快捷键长度".into()); }
    let mut modifiers = HashSet::new();
    let mut key = None;
    for token in value.split('+').map(str::trim) {
        let token = token.to_ascii_lowercase();
        let modifier = match token.as_str() { "ctrl" | "control" => Some("Ctrl"), "alt" => Some("Alt"), "shift" => Some("Shift"), _ => None };
        if let Some(modifier) = modifier {
            if !modifiers.insert(modifier) { return Err("快捷键修饰键重复".into()); }
            continue;
        }
        if key.is_some() { return Err("快捷键只能包含一个主键".into()); }
        let name = match token.as_str() {
            "space" | "spacebar" => "Space", "enter" | "return" => "Enter", "esc" | "escape" => "Escape",
            "arrowup" => "ArrowUp", "arrowdown" => "ArrowDown", "arrowleft" => "ArrowLeft", "arrowright" => "ArrowRight",
            "home" => "Home", "end" => "End", "pageup" => "PageUp", "pagedown" => "PageDown",
            "insert" => "Insert", "delete" => "Delete", "backspace" => "Backspace",
            _ if token.len() == 1 && token.as_bytes()[0].is_ascii_alphanumeric() => { key = Some(token.to_ascii_uppercase()); continue; }
            _ if token.starts_with('f') && token[1..].parse::<u32>().map(|n| (1..=24).contains(&n) && n != 12).unwrap_or(false) => {
                key = Some(format!("F{}", token[1..].parse::<u32>().unwrap())); continue;
            }
            _ => return Err("主键支持字母、数字、方向键、Enter、Escape 或功能键（不包含 F12）；Tab 用于切换焦点".into()),
        };
        key = Some(name.to_string());
    }
    let key = key.ok_or("快捷键缺少主键")?;
    if !modifiers.contains("Ctrl") && !modifiers.contains("Alt") && (key.len() == 1 || key == "Space") {
        return Err("字母、数字和空格快捷键需要 Ctrl 或 Alt，避免影响搜索输入".into());
    }
    let mut names: Vec<&str> = ["Ctrl", "Alt", "Shift"].into_iter().filter(|name| modifiers.contains(name)).collect();
    names.push(&key);
    Ok(names.join("+"))
}
fn validate_shortcuts(shortcuts: BTreeMap<String, String>) -> Result<BTreeMap<String, String>, String> {
    let defaults = default_shortcuts();
    if shortcuts.keys().ne(defaults.keys()) { return Err("快捷键配置缺少操作或包含未知操作".into()); }
    let mut next = BTreeMap::new();
    let mut seen = HashSet::new();
    for (id, value) in shortcuts {
        let key = normalize_shortcut(&value)?;
        if !seen.insert(key.clone()) { return Err(format!("快捷键 {key} 已分配给其他操作")); }
        next.insert(id, key);
    }
    Ok(next)
}

pub fn default_scope() -> String {
    "all".into()
}
pub fn valid_scope(scope: &str) -> bool {
    matches!(scope, "all" | "quick")
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecentSearchInput {
    pub query: String,
    pub scope: String,
    pub view: String,
    pub file_sort: String,
    pub folder_sort: String,
}
impl RecentSearchInput {
    fn validate(&self) -> Result<(), String> {
        if self.query.trim().is_empty()
            || self.query.chars().count() > 1024
            || self.query.chars().any(char::is_control)
        {
            return Err("搜索记录需为 1 到 1024 个字符，且不能包含控制字符".into());
        }
        if !valid_scope(&self.scope)
            || !matches!(self.view.as_str(), "all" | "apps" | "folder" | "file")
            || !matches!(self.file_sort.as_str(), "name" | "modified" | "size")
            || !matches!(self.folder_sort.as_str(), "name" | "modified")
        {
            return Err("无效的搜索范围、分类或排序".into());
        }
        Ok(())
    }
    fn key(&self) -> String {
        serde_json::to_string(&(
            self.query.trim().to_lowercase(),
            &self.scope,
            &self.view,
            &self.file_sort,
            &self.folder_sort,
        ))
        .expect("string tuple")
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentSearch {
    pub id: String,
    #[serde(flatten)]
    pub input: RecentSearchInput,
    pub at: u64,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchPreferences {
    pub scope: String,
    pub history: Vec<RecentSearch>,
    pub shortcuts: BTreeMap<String, String>,
}
impl Default for SearchPreferences {
    fn default() -> Self {
        Self {
            scope: default_scope(),
            history: Vec::new(),
            shortcuts: default_shortcuts(),
        }
    }
}
impl SearchPreferences {
    fn sanitize(&mut self) {
        let mut shortcuts = default_shortcuts();
        for (id, value) in &self.shortcuts { if shortcuts.contains_key(id) { shortcuts.insert(id.clone(), value.clone()); } }
        self.shortcuts = validate_shortcuts(shortcuts).unwrap_or_else(|_| default_shortcuts());
        if !valid_scope(&self.scope) {
            self.scope = default_scope();
        }
        let mut seen = std::collections::HashSet::new();
        self.history.retain(|entry| {
            !entry.id.is_empty()
                && entry.id.len() <= 80
                && !entry.id.chars().any(char::is_control)
                && entry.input.validate().is_ok()
                && seen.insert(entry.input.key())
        });
        self.history.truncate(20);
    }
    fn remember(&mut self, mut input: RecentSearchInput, at: u64) -> Result<(), String> {
        input.validate()?;
        input.query = input.query.trim().to_string();
        let key = input.key();
        let id = self
            .history
            .iter()
            .find(|entry| entry.input.key() == key)
            .map(|entry| entry.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        self.history.retain(|entry| entry.input.key() != key);
        self.history.insert(0, RecentSearch { id, input, at });
        self.history.truncate(20);
        Ok(())
    }
}
#[derive(Clone)]
pub struct SearchPreferencesState {
    data: Arc<Mutex<SearchPreferences>>,
    path: PathBuf,
}
impl SearchPreferencesState {
    pub fn load(dirs: &AppDirs) -> Self {
        let path = dirs.config.join("search-preferences.json");
        let mut data: SearchPreferences = if std::fs::metadata(&path)
            .map(|meta| meta.len() > 2 * 1024 * 1024)
            .unwrap_or(false)
        {
            SearchPreferences::default()
        } else {
            store::load_or(&path, SearchPreferences::default)
        };
        data.sanitize();
        Self {
            data: Arc::new(Mutex::new(data)),
            path,
        }
    }
    pub(crate) fn snapshot(&self) -> SearchPreferences {
        self.data.lock().clone()
    }
    #[cfg(test)]
    fn update(
        &self,
        edit: impl FnOnce(&mut SearchPreferences) -> Result<(), String>,
    ) -> Result<SearchPreferences, String> {
        self.commit(None, edit)
    }
    fn commit(
        &self,
        app: Option<&AppHandle>,
        edit: impl FnOnce(&mut SearchPreferences) -> Result<(), String>,
    ) -> Result<SearchPreferences, String> {
        let mut current = self.data.lock();
        let mut next = current.clone();
        edit(&mut next)?;
        store::atomic_save(&self.path, &next)?;
        *current = next.clone();
        if let Some(app) = app {
            let _ = app.emit("search-preferences-changed", &next);
        }
        Ok(next)
    }
}
fn authorize(window: &WebviewWindow, allow_settings: bool) -> Result<(), String> {
    if window.label() == "search" || (allow_settings && window.label() == "settings") {
        Ok(())
    } else {
        Err("此窗口无权访问搜索记录".into())
    }
}
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}
#[tauri::command]
pub fn get_search_preferences(
    window: WebviewWindow,
    state: State<SearchPreferencesState>,
) -> Result<SearchPreferences, String> {
    authorize(&window, true)?;
    Ok(state.snapshot())
}
#[tauri::command]
pub async fn set_search_scope(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, SearchPreferencesState>,
    scope: String,
) -> Result<SearchPreferences, String> {
    authorize(&window, true)?;
    if !valid_scope(&scope) {
        return Err("搜索范围必须为快速或全盘".into());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.commit(Some(&app), |data| {
            data.scope = scope;
            Ok(())
        })
    })
    .await
    .map_err(|error| error.to_string())?
}
#[tauri::command]
pub async fn set_search_shortcuts(
    window: WebviewWindow, app: AppHandle, state: State<'_, SearchPreferencesState>,
    shortcuts: BTreeMap<String, String>,
) -> Result<SearchPreferences, String> {
    authorize(&window, true)?;
    let shortcuts = validate_shortcuts(shortcuts)?;
    let global = app.state::<crate::search_window::SearchHotkeyState>().current_shortcut();
    if shortcuts.values().any(|key| key == &global) { return Err("窗口内快捷键不能与全局搜索快捷键相同".into()); }
    if app.try_state::<crate::gestures::GestureState>().is_some_and(|state| {
        let config = state.config(); config.enabled && shortcuts.values().any(|key| key == &config.shortcut)
    }) { return Err("窗口内快捷键不能与已开启的手势快捷键相同".into()); }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.commit(Some(&app), |data| { data.shortcuts = shortcuts; Ok(()) }))
        .await.map_err(|error| error.to_string())?
}
#[tauri::command]
pub async fn remember_search(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, SearchPreferencesState>,
    entry: RecentSearchInput,
) -> Result<SearchPreferences, String> {
    authorize(&window, false)?;
    entry.validate()?;
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.commit(Some(&app), |data| data.remember(entry, now_ms()))
    })
    .await
    .map_err(|error| error.to_string())?
}
#[tauri::command]
pub async fn remove_recent_search(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, SearchPreferencesState>,
    id: String,
) -> Result<SearchPreferences, String> {
    authorize(&window, false)?;
    if id.len() > 80 {
        return Err("无效的搜索记录 ID".into());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.commit(Some(&app), |data| {
            data.history.retain(|entry| entry.id != id);
            Ok(())
        })
    })
    .await
    .map_err(|error| error.to_string())?
}
#[tauri::command]
pub async fn clear_recent_searches(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, SearchPreferencesState>,
) -> Result<SearchPreferences, String> {
    authorize(&window, true)?;
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.commit(Some(&app), |data| {
            data.history.clear();
            Ok(())
        })
    })
    .await
    .map_err(|error| error.to_string())?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_validate_duplicates_and_restore_legacy_defaults() {
        let mut data: SearchPreferences = serde_json::from_str(r#"{"scope":"quick","history":[]}"#).unwrap();
        data.sanitize();
        assert_eq!(data.shortcuts, default_shortcuts());
        let mut custom = default_shortcuts();
        custom.insert("focus".into(), " shift + control + f ".into());
        assert_eq!(validate_shortcuts(custom).unwrap()["focus"], "Ctrl+Shift+F");
        for value in ["A", "Shift+A", "Space", "Ctrl+Ctrl+K", "Win+K", "Ctrl+A+B", "Ctrl", "Tab", "F12", "Ctrl+F25", ""] {
            assert!(normalize_shortcut(value).is_err(), "accepted {value}");
        }
        let mut duplicate = default_shortcuts();
        duplicate.insert("focus".into(), "Ctrl+3".into());
        assert!(validate_shortcuts(duplicate).is_err());
        let mut unknown = default_shortcuts();
        unknown.insert("unknown".into(), "Ctrl+8".into());
        assert!(validate_shortcuts(unknown).is_err());
    }
    fn input(query: &str) -> RecentSearchInput {
        RecentSearchInput {
            query: query.into(),
            scope: "all".into(),
            view: "file".into(),
            file_sort: "name".into(),
            folder_sort: "name".into(),
        }
    }
    #[test]
    fn recent_records_deduplicate_promote_and_preserve_scope() {
        let mut data = SearchPreferences::default();
        data.remember(input(" ReadMe "), 1).unwrap();
        let id = data.history[0].id.clone();
        data.remember(input("other"), 2).unwrap();
        data.remember(input("README"), 3).unwrap();
        assert_eq!(data.history.len(), 2);
        assert_eq!(data.history[0].id, id);
        assert_eq!(data.history[0].at, 3);
        let mut quick = input("README");
        quick.scope = "quick".into();
        data.remember(quick, 4).unwrap();
        assert_eq!(data.history.len(), 3);
        for index in 0..30 {
            data.remember(input(&format!("query{index}")), index)
                .unwrap();
        }
        assert_eq!(data.history.len(), 20);
    }
    #[test]
    fn invalid_records_never_enter_history() {
        let mut data = SearchPreferences::default();
        for query in [" ", "a\0b"] {
            assert!(data.remember(input(query), 1).is_err());
        }
        let mut bad = input("valid");
        bad.view = "home".into();
        assert!(data.remember(bad, 1).is_err());
        assert!(data.history.is_empty());
    }
    #[test]
    fn persistence_reopen_failure_and_clear_are_consistent() {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("search-history-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&base).unwrap();
        let dirs = AppDirs {
            config: base.clone(),
            cache: base.clone(),
            logs: base.clone(),
        };
        let state = SearchPreferencesState::load(&dirs);
        state
            .update(|data| {
                data.scope = "quick".into();
                data.shortcuts.insert("focus".into(), "Ctrl+Shift+F".into());
                data.remember(input("中文 路径"), 10)
            })
            .unwrap();
        let reopened = SearchPreferencesState::load(&dirs);
        assert_eq!(reopened.snapshot().scope, "quick");
        assert_eq!(reopened.snapshot().shortcuts["focus"], "Ctrl+Shift+F");
        assert_eq!(reopened.snapshot().history[0].input.query, "中文 路径");
        let failed = SearchPreferencesState {
            data: reopened.data.clone(),
            path: base.join("missing").join("state.json"),
        };
        assert!(failed
            .update(|data| {
                data.scope = "all".into();
                Ok(())
            })
            .is_err());
        assert_eq!(reopened.snapshot().scope, "quick");
        reopened
            .update(|data| {
                data.history.clear();
                Ok(())
            })
            .unwrap();
        assert!(SearchPreferencesState::load(&dirs)
            .snapshot()
            .history
            .is_empty());
    }
}
