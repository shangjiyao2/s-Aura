//! 应用目录与用户偏好。目录可重建，固定项、别名和使用记录独立持久化。

#[cfg(test)]
mod tests;
mod windows;
mod activation;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

use crate::config::{store, AppDirs};

const SCHEMA_VERSION: u32 = 1;
const MAX_APPS: usize = 5000;
const MAX_CUSTOM_APPS: usize = 256;
const ICON_ENTRIES: usize = 192;
const ICON_BYTES: usize = 16 * 1024 * 1024;
const LAUNCHER_EVENT: &str = "launcher-apps-changed";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherApp {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub source: String,
    pub location: String,
    pub aliases: Vec<String>,
    pub pinned: bool,
    pub hidden: bool,
    pub last_used: u64,
    pub launch_count: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherSnapshot {
    pub apps: Vec<LauncherApp>,
    pub ready: bool,
    pub refreshing: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LauncherAppPatch {
    pub pinned: Option<bool>,
    pub hidden: Option<bool>,
    pub aliases: Option<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum LaunchTarget {
    File { path: String },
    Packaged { aumid: String },
    Shell { parsing_name: String },
}

impl LaunchTarget {
    fn icon_location(&self) -> String {
        match self {
            Self::File { path } => path.clone(),
            Self::Packaged { aumid } => format!("shell:AppsFolder\\{aumid}"),
            Self::Shell { parsing_name } => parsing_name.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogEntry {
    id: String,
    identity: String,
    name: String,
    kind: String,
    source: String,
    location: String,
    target: LaunchTarget,
    /// AppsFolder 的直接 EXE 投影不提供工作目录，不能当作独立完整启动入口。
    #[serde(default)]
    directory_unknown: bool,
    #[serde(default)]
    alternate_names: Vec<String>,
}

impl CatalogEntry {
    fn new(
        name: String,
        source: &str,
        location: String,
        target: LaunchTarget,
        identity: String,
    ) -> Self {
        let kind = if matches!(target, LaunchTarget::Packaged { .. }) {
            "packaged"
        } else {
            "desktop"
        };
        Self {
            id: stable_id(&identity),
            identity,
            name,
            kind: kind.into(),
            source: source.into(),
            location,
            target,
            directory_unknown: false,
            alternate_names: Vec::new(),
        }
    }

    fn valid(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.len() <= 2048
            && self.id == stable_id(&self.identity)
            && self.identity.len() <= 131072
            && matches!(self.kind.as_str(), "desktop" | "packaged")
            && matches!(
                self.source.as_str(),
                "startMenu" | "windows" | "desktop" | "custom"
            )
            && !self.location.contains(char::from(0))
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppPreference {
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    pin_order: u64,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    last_used: u64,
    #[serde(default)]
    launch_count: u64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Preferences {
    version: u32,
    #[serde(default)]
    apps: BTreeMap<String, AppPreference>,
    #[serde(default)]
    custom_apps: Vec<CatalogEntry>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            apps: BTreeMap::new(),
            custom_apps: Vec::new(),
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogCache {
    version: u32,
    apps: Vec<CatalogEntry>,
}

#[derive(Default)]
struct IconCache {
    values: HashMap<(String, u32), (String, u64)>,
    bytes: usize,
    tick: u64,
}

impl IconCache {
    fn get(&mut self, key: &(String, u32)) -> Option<String> {
        self.tick = self.tick.saturating_add(1);
        let (data, touched) = self.values.get_mut(key)?;
        *touched = self.tick;
        Some(data.clone())
    }

    fn insert(&mut self, key: (String, u32), data: String) {
        if data.len() > ICON_BYTES / 4 {
            return;
        }
        if let Some((previous, _)) = self.values.remove(&key) {
            self.bytes -= previous.len();
        }
        self.tick = self.tick.saturating_add(1);
        self.bytes += data.len();
        self.values.insert(key, (data, self.tick));
        while self.values.len() > ICON_ENTRIES || self.bytes > ICON_BYTES {
            let Some(oldest) = self
                .values
                .iter()
                .min_by_key(|(_, (_, tick))| *tick)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some((data, _)) = self.values.remove(&oldest) {
                self.bytes -= data.len();
            }
        }
    }
}

struct LauncherInner {
    preferences: Preferences,
    catalog: Vec<CatalogEntry>,
    ready: bool,
    refreshing: bool,
    error: Option<String>,
    in_flight: HashSet<String>,
    icons: IconCache,
}

#[derive(Clone)]
pub struct LauncherState {
    inner: Arc<Mutex<LauncherInner>>,
    preferences_path: PathBuf,
    cache_path: PathBuf,
}

impl LauncherState {
    pub fn load(dirs: &AppDirs) -> Self {
        let preferences_path = dirs.config.join("launcher.json");
        let cache_path = dirs.cache.join("launcher-apps.json");
        let mut preferences: Preferences = store::load_or(&preferences_path, Preferences::default);
        if preferences.version != SCHEMA_VERSION {
            preferences = Preferences::default();
        }
        preferences.custom_apps.retain(CatalogEntry::valid);
        preferences.custom_apps.truncate(MAX_CUSTOM_APPS);
        let cache: CatalogCache = store::load_or(&cache_path, CatalogCache::default);
        let ready = cache.version == SCHEMA_VERSION;
        let mut entries = if ready { cache.apps } else { Vec::new() };
        entries.extend(preferences.custom_apps.iter().cloned());
        let catalog = deduplicate(entries);
        Self {
            inner: Arc::new(Mutex::new(LauncherInner {
                preferences,
                catalog,
                ready,
                refreshing: false,
                error: None,
                in_flight: HashSet::new(),
                icons: IconCache::default(),
            })),
            preferences_path,
            cache_path,
        }
    }

    pub fn snapshot(&self) -> LauncherSnapshot {
        snapshot(&self.inner.lock())
    }

    /// 立即返回缓存；首次收集和后续刷新均在阻塞工作线程执行。
    pub fn start_refresh(&self, app: AppHandle) {
        {
            let mut inner = self.inner.lock();
            if inner.refreshing {
                return;
            }
            inner.refreshing = true;
            inner.error = None;
        }
        let state = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let collected = std::panic::catch_unwind(windows::collect)
                .unwrap_or_else(|_| Err("应用目录收集异常，已保留原目录".into()));
            let updated = state.finish_refresh(collected);
            let _ = app.emit(LAUNCHER_EVENT, updated);
        });
    }

    fn finish_refresh(&self, collected: Result<Vec<CatalogEntry>, String>) -> LauncherSnapshot {
        let mut inner = self.inner.lock();
        inner.refreshing = false;
        match collected {
            Ok(mut entries) => {
                entries.extend(inner.preferences.custom_apps.iter().cloned());
                let catalog = deduplicate(entries);
                let cache = CatalogCache {
                    version: SCHEMA_VERSION,
                    apps: catalog.clone(),
                };
                inner.error = store::atomic_save(&self.cache_path, &cache).err();
                inner.catalog = catalog;
                inner.ready = true;
                inner.icons = IconCache::default();
            }
            Err(error) => {
                inner.error = Some(error);
            }
        }
        snapshot(&inner)
    }

    fn update(&self, id: &str, patch: LauncherAppPatch) -> Result<LauncherSnapshot, String> {
        let aliases = patch.aliases.map(normalize_aliases).transpose()?;
        let mut inner = self.inner.lock();
        if !inner.catalog.iter().any(|entry| entry.id == id) {
            return Err("应用不存在，请刷新目录".into());
        }
        let mut preferences = inner.preferences.clone();
        if let Some(pinned) = patch.pinned {
            set_pinned(&mut preferences, id, pinned);
        }
        let pref = preferences.apps.entry(id.to_string()).or_default();
        if let Some(hidden) = patch.hidden {
            pref.hidden = hidden;
        }
        if let Some(aliases) = aliases {
            pref.aliases = aliases;
        }
        store::atomic_save(&self.preferences_path, &preferences)?;
        inner.preferences = preferences;
        Ok(snapshot(&inner))
    }

    fn add_custom(&self, entry: CatalogEntry) -> Result<LauncherSnapshot, String> {
        let mut inner = self.inner.lock();
        let mut preferences = inner.preferences.clone();
        if !preferences
            .custom_apps
            .iter()
            .any(|existing| existing.id == entry.id)
        {
            if preferences.custom_apps.len() >= MAX_CUSTOM_APPS {
                return Err("手动添加的应用数量已达上限".into());
            }
            preferences.custom_apps.push(entry.clone());
        }
        set_pinned(&mut preferences, &entry.id, true);
        let pref = preferences.apps.entry(entry.id.clone()).or_default();
        pref.hidden = false;
        store::atomic_save(&self.preferences_path, &preferences)?;
        inner.preferences = preferences;
        let mut catalog = inner.catalog.clone();
        catalog.push(entry);
        inner.catalog = deduplicate(catalog);
        Ok(snapshot(&inner))
    }

    /// 隔离测试夹具专用，不注册为 IPC，也不影响真实应用目录。
    #[cfg(test)]
    pub(crate) fn add_test_shortcut(
        &self,
        path: &std::path::Path,
    ) -> Result<LauncherSnapshot, String> {
        self.add_custom(windows::test_file_entry(path)?)
    }

    fn launch(&self, id: &str) -> Result<(), String> {
        let target = {
            let mut inner = self.inner.lock();
            let entry = inner
                .catalog
                .iter()
                .find(|entry| entry.id == id)
                .ok_or("应用不存在，请刷新目录")?
                .clone();
            if inner
                .preferences
                .apps
                .get(id)
                .map(|pref| pref.hidden)
                .unwrap_or(false)
            {
                return Err("该应用已隐藏".into());
            }
            if !inner.in_flight.insert(id.to_string()) {
                return Err("该应用正在启动".into());
            }
            entry.target
        };
        let _guard = LaunchGuard {
            state: self.clone(),
            id: id.to_string(),
        };
        windows::launch(&target)?;
        let mut inner = self.inner.lock();
        finish_launch_record(&mut inner, id, now_ms(), |preferences| {
            store::atomic_save(&self.preferences_path, preferences)
        });
        Ok(())
    }

    fn icon(&self, id: &str, size: u32) -> Result<String, String> {
        if !(16..=256).contains(&size) {
            return Err("图标大小须在 16 到 256 之间".into());
        }
        let key = (id.to_string(), size);
        let location = {
            let mut inner = self.inner.lock();
            let entry = inner
                .catalog
                .iter()
                .find(|entry| entry.id == id)
                .ok_or("应用不存在，请刷新目录")?
                .clone();
            if let Some(hit) = inner.icons.get(&key) {
                return Ok(hit);
            }
            entry.target.icon_location()
        };
        let data = windows::icon(&location, size)?;
        self.inner.lock().icons.insert(key, data.clone());
        Ok(data)
    }

    pub(crate) fn binding_app(&self, id: &str) -> Result<LauncherApp, String> {
        self.snapshot().apps.into_iter()
            .find(|app| app.id == id && !app.hidden)
            .ok_or_else(|| "绑定应用不存在或已隐藏，请刷新应用目录并重新绑定".into())
    }

    /// 手势自动执行专用：先切换已有窗口，否则保留原 EXE/LNK/AUMID 启动语义。
    pub(crate) fn activate_app(&self, id: &str) -> Result<String, String> {
        let (entry, last_used) = {
            let mut inner = self.inner.lock();
            let entry = inner.catalog.iter().find(|entry| entry.id == id)
                .cloned().ok_or("绑定应用不存在，请重新绑定")?;
            if inner.preferences.apps.get(id).is_some_and(|pref| pref.hidden) {
                return Err("绑定应用已隐藏，请重新绑定".into());
            }
            if !inner.in_flight.insert(id.into()) {
                return Err("该应用正在启动或切换".into());
            }
            let last_used = inner.preferences.apps.get(id).map(|pref| pref.last_used).unwrap_or(0);
            (entry, last_used)
        };
        let _guard = LaunchGuard { state: self.clone(), id: id.into() };
        let result = if activation::switch_existing(&entry)? {
            "switched"
        } else {
            if now_ms().saturating_sub(last_used) < 2000 {
                return Err("应用刚刚启动，窗口尚未出现，请稍后重试".into());
            }
            windows::launch(&entry.target)?;
            "launched"
        };
        let mut inner = self.inner.lock();
        if result == "launched" {
            finish_launch_record(&mut inner, id, now_ms(), |preferences| store::atomic_save(&self.preferences_path, preferences));
        } else {
            inner.preferences.apps.entry(id.into()).or_default().last_used = now_ms();
            if let Err(error) = store::atomic_save(&self.preferences_path, &inner.preferences) {
                tracing::warn!(%error, "launcher history save failed after accepted switch");
                inner.error = Some(format!("应用已切换，但使用记录保存失败：{error}"));
            }
        }
        Ok(result.into())
    }
}

struct LaunchGuard {
    state: LauncherState,
    id: String,
}
impl Drop for LaunchGuard {
    fn drop(&mut self) {
        self.state.inner.lock().in_flight.remove(&self.id);
    }
}

fn snapshot(inner: &LauncherInner) -> LauncherSnapshot {
    let mut apps: Vec<LauncherApp> = inner
        .catalog
        .iter()
        .map(|entry| {
            let preference = inner
                .preferences
                .apps
                .get(&entry.id)
                .cloned()
                .unwrap_or_default();
            let mut aliases = preference.aliases;
            for name in &entry.alternate_names {
                if !aliases.iter().any(|alias| alias.eq_ignore_ascii_case(name)) {
                    aliases.push(name.clone());
                }
            }
            LauncherApp {
                id: entry.id.clone(),
                name: entry.name.clone(),
                kind: entry.kind.clone(),
                source: entry.source.clone(),
                location: entry.location.clone(),
                aliases,
                pinned: preference.pinned,
                hidden: preference.hidden,
                last_used: preference.last_used,
                launch_count: preference.launch_count,
            }
        })
        .collect();
    // stable sort：固定项按加入顺序；未固定项保持目录顺序。隐藏不改变固定顺序。
    apps.sort_by_key(|app| {
        if app.pinned {
            (
                0,
                inner
                    .preferences
                    .apps
                    .get(&app.id)
                    .map(|pref| pref.pin_order)
                    .unwrap_or(0),
            )
        } else {
            (1, 0)
        }
    });
    LauncherSnapshot {
        apps,
        ready: inner.ready,
        refreshing: inner.refreshing,
        error: inner.error.clone(),
    }
}

fn normalize_aliases(aliases: Vec<String>) -> Result<Vec<String>, String> {
    if aliases.len() > 16 {
        return Err("每个应用最多设置 16 个别名".into());
    }
    let mut normalized: Vec<String> = Vec::new();
    for alias in aliases {
        let alias = alias.trim();
        if alias.chars().count() > 80 || alias.chars().any(char::is_control) {
            return Err("别名最长 80 个字符，且不能包含控制字符".into());
        }
        if !alias.is_empty()
            && !normalized
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(alias))
        {
            normalized.push(alias.to_string());
        }
    }
    Ok(normalized)
}

fn set_pinned(preferences: &mut Preferences, id: &str, pinned: bool) {
    let next_order = preferences
        .apps
        .values()
        .map(|pref| pref.pin_order)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let pref = preferences.apps.entry(id.to_string()).or_default();
    if pinned && !pref.pinned {
        pref.pin_order = next_order;
    }
    if !pinned {
        pref.pin_order = 0;
    }
    pref.pinned = pinned;
}

fn source_rank(source: &str) -> u8 {
    match source {
        "startMenu" => 0,
        "custom" => 1,
        "desktop" => 2,
        _ => 3,
    }
}

fn deduplicate(entries: Vec<CatalogEntry>) -> Vec<CatalogEntry> {
    let mut by_identity: BTreeMap<String, CatalogEntry> = BTreeMap::new();
    for entry in reconcile_projections(entries.into_iter().filter(CatalogEntry::valid).collect()) {
        match by_identity.entry(entry.identity.clone()) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(entry);
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                let previous = slot.get().clone();
                let (mut preferred, alternate) =
                    if source_rank(&entry.source) < source_rank(&previous.source) {
                        (entry, previous)
                    } else {
                        (previous, entry)
                    };
                for name in std::iter::once(alternate.name).chain(alternate.alternate_names) {
                    if name != preferred.name
                        && preferred.alternate_names.len() < 16
                        && !preferred.alternate_names.contains(&name)
                    {
                        preferred.alternate_names.push(name);
                    }
                }
                slot.insert(preferred);
            }
        }
    }
    let mut entries: Vec<_> = by_identity.into_values().collect();
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    entries.truncate(MAX_APPS);
    entries
}

/// 只消除缺失工作目录的系统投影，完整快捷方式之间仍使用完整身份去重。
fn reconcile_projections(mut entries: Vec<CatalogEntry>) -> Vec<CatalogEntry> {
    let mut authoritative: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        if !entry.directory_unknown {
            if let Some(key) = executable_arguments_key(entry) {
                authoritative.entry(key).or_default().push(index);
            }
        }
    }
    let mut suppressed = HashSet::new();
    for index in 0..entries.len() {
        if !entries[index].directory_unknown {
            continue;
        }
        let Some(key) = executable_arguments_key(&entries[index]) else {
            continue;
        };
        let Some(matches) = authoritative.get(&key) else {
            continue;
        };
        let names: Vec<String> = std::iter::once(entries[index].name.clone())
            .chain(entries[index].alternate_names.iter().cloned())
            .collect();
        for matched in matches {
            let entry = &mut entries[*matched];
            for name in &names {
                if *name != entry.name
                    && entry.alternate_names.len() < 16
                    && !entry.alternate_names.contains(name)
                {
                    entry.alternate_names.push(name.clone());
                }
            }
        }
        suppressed.insert(index);
    }
    entries
        .into_iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            if suppressed.contains(&index) {
                None
            } else {
                Some(entry)
            }
        })
        .collect()
}

fn executable_arguments_key(entry: &CatalogEntry) -> Option<(String, String)> {
    if entry.kind != "desktop" {
        return None;
    }
    let encoded = entry.identity.strip_prefix("desktop:")?;
    let (target, arguments, _directory): (String, String, String) =
        serde_json::from_str(encoded).ok()?;
    Some((normalize_path(&target), arguments))
}

fn normalize_path(path: &str) -> String {
    let path = path.trim().replace('/', "\\");
    let path = path.strip_prefix("\\\\?\\").unwrap_or(&path);
    path.trim_end_matches('\\').to_lowercase()
}

fn desktop_identity(target: &str, arguments: &str, directory: &str) -> String {
    // 参数保持大小写与内容；仅文件系统路径按 Windows 语义规范化。
    format!(
        "desktop:{}",
        serde_json::to_string(&(normalize_path(target), arguments, normalize_path(directory)))
            .expect("string tuple serialization")
    )
}

fn packaged_identity(aumid: &str) -> String {
    format!("packaged:{aumid}")
}

fn stable_id(identity: &str) -> String {
    fn hash(bytes: &[u8], seed: u64) -> u64 {
        bytes.iter().fold(seed, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
        })
    }
    format!(
        "app-{:016x}{:016x}",
        hash(identity.as_bytes(), 0xcbf29ce484222325),
        hash(identity.as_bytes(), 0x84222325cbf29ce4)
    )
}

fn record_launch(preference: &mut AppPreference, timestamp: u64) {
    preference.last_used = timestamp;
    preference.launch_count = preference.launch_count.saturating_add(1);
}

fn finish_launch_record(
    inner: &mut LauncherInner,
    id: &str,
    timestamp: u64,
    save: impl FnOnce(&Preferences) -> Result<(), String>,
) {
    let pref = inner.preferences.apps.entry(id.to_string()).or_default();
    record_launch(pref, timestamp);
    // 系统已接受启动。历史写入失败不返回启动失败，避免 UI 重试再次启动。
    if let Err(error) = save(&inner.preferences) {
        tracing::warn!(%error, "launcher history save failed after accepted launch");
        inner.error = Some(format!("应用已启动，但使用记录保存失败：{error}"));
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

/// 应用 setup 使用：状态需先经 manage 注册。
pub fn start_refresh(app: AppHandle) {
    let state = app.state::<LauncherState>().inner().clone();
    state.start_refresh(app);
}

fn authorize(window: &WebviewWindow, allow_settings: bool) -> Result<(), String> {
    if window.label() == "search" || (allow_settings && window.label() == "settings") {
        Ok(())
    } else {
        Err("此窗口无权访问应用启动器".into())
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn launcher_snapshot(
    window: WebviewWindow,
    state: State<'_, LauncherState>,
) -> Result<LauncherSnapshot, String> {
    authorize(&window, true)?;
    Ok(state.snapshot())
}

#[tauri::command]
pub fn refresh_launcher_apps(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, LauncherState>,
) -> Result<LauncherSnapshot, String> {
    authorize(&window, true)?;
    state.start_refresh(app);
    Ok(state.snapshot())
}

#[tauri::command]
pub async fn update_launcher_app(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, LauncherState>,
    id: String,
    patch: LauncherAppPatch,
) -> Result<LauncherSnapshot, String> {
    authorize(&window, true)?;
    let state = state.inner().clone();
    blocking(move || {
        let snapshot = state.update(&id, patch)?;
        let _ = app.emit(LAUNCHER_EVENT, &snapshot);
        Ok(snapshot)
    }).await
}

#[tauri::command]
pub async fn launch_launcher_app(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, LauncherState>,
    id: String,
) -> Result<(), String> {
    authorize(&window, false)?;
    let state = state.inner().clone();
    blocking(move || {
        state.launch(&id)?;
        let _ = app.emit(LAUNCHER_EVENT, state.snapshot());
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn get_launcher_icon(
    window: WebviewWindow,
    state: State<'_, LauncherState>,
    id: String,
    size: u32,
) -> Result<String, String> {
    authorize(&window, false)?;
    let state = state.inner().clone();
    blocking(move || state.icon(&id, size)).await
}

#[tauri::command]
pub async fn pick_launcher_app(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, LauncherState>,
) -> Result<LauncherSnapshot, String> {
    authorize(&window, true)?;
    let owner = window.hwnd().map_err(|error| error.to_string())?.0 as isize;
    let state = state.inner().clone();
    blocking(move || {
        let snapshot = match windows::pick(owner)? {
            Some(entry) => state.add_custom(entry)?,
            None => state.snapshot(),
        };
        let _ = app.emit(LAUNCHER_EVENT, &snapshot);
        Ok(snapshot)
    })
    .await
}
