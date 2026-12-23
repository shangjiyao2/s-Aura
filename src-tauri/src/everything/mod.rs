//! Everything 只提供文件索引；结果 ID、文件操作与 UI 权限由应用维护。

mod desktop;
mod ipc;
mod matching;
mod operations;
mod protocol;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{State, WebviewWindow};

const MAX_RESULTS: usize = 2048;
fn default_scope() -> String {
    "all".into()
}
const MAX_ICON_ENTRIES: usize = 128;
const MAX_ICON_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EverythingStatus {
    pub available: bool,
    pub version: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFileItem {
    pub id: String,
    pub name: String,
    pub path: String,
    pub parent_path: String,
    pub kind: String,
    pub extension: String,
    pub size: Option<u64>,
    pub modified: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileSearchRequest {
    #[serde(default = "default_scope")]
    pub scope: String,
    pub query: String,
    pub category: String,
    pub offset: u32,
    pub limit: u32,
    pub sort: String,
    pub request_id: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSearchPage {
    pub items: Vec<SearchFileItem>,
    pub total: u32,
    pub offset: u32,
    pub limit: u32,
    pub has_more: bool,
    pub request_id: u64,
    pub sort_applied: bool,
}

impl FileSearchRequest {
    fn validate(&self) -> Result<(), String> {
        if !matches!(self.scope.as_str(), "all" | "quick") {
            return Err("搜索范围必须为快速或全盘".into());
        }
        if !matches!(self.category.as_str(), "file" | "folder") {
            return Err("搜索分类必须为文件或文件夹".into());
        }
        if !matches!(self.sort.as_str(), "name" | "modified" | "size") {
            return Err("不支持的搜索排序".into());
        }
        if !(1..=100).contains(&self.limit) || self.offset.checked_add(self.limit).is_none() {
            return Err("每页须为 1 到 100 条，且分页位置不能溢出".into());
        }
        if self.query.chars().count() > 1024 || self.query.chars().any(char::is_control) {
            return Err("搜索内容最长 1024 个字符，且不能包含控制字符".into());
        }
        Ok(())
    }
}

#[derive(Clone)]
struct RegisteredResult {
    item: SearchFileItem,
    touched: u64,
}

#[derive(Default)]
struct ResultRegistry {
    entries: HashMap<String, RegisteredResult>,
    paths: HashMap<String, String>,
    tick: u64,
}

impl ResultRegistry {
    fn register(&mut self, mut item: SearchFileItem) -> SearchFileItem {
        self.tick = self.tick.saturating_add(1);
        let key = result_key(&item);
        let id = self
            .paths
            .get(&key)
            .cloned()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        item.id = id.clone();
        self.paths.insert(key, id.clone());
        self.entries.insert(
            id,
            RegisteredResult {
                item: item.clone(),
                touched: self.tick,
            },
        );
        while self.entries.len() > MAX_RESULTS {
            let Some(id) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.touched)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            if let Some(entry) = self.entries.remove(&id) {
                self.paths.remove(&result_key(&entry.item));
            }
        }
        item
    }

    fn resolve(&mut self, id: &str) -> Result<SearchFileItem, String> {
        if id.len() > 64 {
            return Err("无效的搜索结果 ID".into());
        }
        self.tick = self.tick.saturating_add(1);
        let entry = self
            .entries
            .get_mut(id)
            .ok_or("搜索结果已过期，请重新搜索")?;
        entry.touched = self.tick;
        Ok(entry.item.clone())
    }
}

fn result_key(item: &SearchFileItem) -> String {
    format!("{}:{}", item.kind, item.path.to_lowercase())
}

#[derive(Default)]
struct IconCache {
    entries: HashMap<(String, u32), (String, u64)>,
    bytes: usize,
    tick: u64,
}

impl IconCache {
    fn get(&mut self, key: &(String, u32)) -> Option<String> {
        self.tick = self.tick.saturating_add(1);
        let (data, touched) = self.entries.get_mut(key)?;
        *touched = self.tick;
        Some(data.clone())
    }
    fn insert(&mut self, key: (String, u32), data: String) {
        if data.len() > MAX_ICON_BYTES / 4 {
            return;
        }
        if let Some((previous, _)) = self.entries.remove(&key) {
            self.bytes -= previous.len();
        }
        self.tick = self.tick.saturating_add(1);
        self.bytes += data.len();
        self.entries.insert(key, (data, self.tick));
        while self.entries.len() > MAX_ICON_ENTRIES || self.bytes > MAX_ICON_BYTES {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, touched))| *touched)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some((data, _)) = self.entries.remove(&oldest) {
                self.bytes -= data.len();
            }
        }
    }
}

#[derive(Clone)]
pub struct EverythingState {
    desktop: Arc<Mutex<Option<(std::time::Instant, Vec<SearchFileItem>)>>>,
    #[cfg(test)]
    test_unavailable: Arc<AtomicBool>,
    worker: Arc<ipc::Worker>,
    results: Arc<Mutex<ResultRegistry>>,
    icons: Arc<Mutex<IconCache>>,
}

impl EverythingState {
    pub fn new() -> Self {
        Self {
            desktop: Arc::new(Mutex::new(None)),
            #[cfg(test)]
            test_unavailable: Arc::new(AtomicBool::new(false)),
            worker: Arc::new(ipc::Worker::start()),
            results: Arc::new(Mutex::new(ResultRegistry::default())),
            icons: Arc::new(Mutex::new(IconCache::default())),
        }
    }

    pub fn shutdown(&self) {
        self.worker.shutdown();
    }
    pub fn refresh_desktop(&self) {
        self.desktop.lock().take();
    }

    pub fn status(&self) -> EverythingStatus {
        #[cfg(test)]
        if self.test_unavailable.load(Ordering::Acquire) {
            return EverythingStatus {
                available: false,
                version: None,
                error: Some("模拟 Everything 不可用（隔离联调）".into()),
            };
        }
        self.worker
            .status()
            .unwrap_or_else(|error| EverythingStatus {
                available: false,
                version: None,
                error: Some(error),
            })
    }

    pub fn search(&self, request: FileSearchRequest) -> Result<FileSearchPage, String> {
        request.validate()?;
        if let Some(page) = empty_query_page(&request) {
            return Ok(page);
        }
        if request.scope == "quick" {
            let mut cache = self.desktop.lock();
            if cache
                .as_ref()
                .map(|(time, _)| time.elapsed() >= std::time::Duration::from_secs(5))
                .unwrap_or(true)
            {
                *cache = Some((std::time::Instant::now(), desktop::collect()?));
            }
            let (items, total) = desktop::select(&cache.as_ref().unwrap().1, &request);
            drop(cache);
            let has_more = request.offset.saturating_add(items.len() as u32) < total;
            let mut registry = self.results.lock();
            return Ok(FileSearchPage {
                items: items
                    .into_iter()
                    .map(|item| registry.register(item))
                    .collect(),
                total,
                offset: request.offset,
                limit: request.limit,
                has_more,
                request_id: request.request_id,
                sort_applied: true,
            });
        }
        #[cfg(test)]
        if self.test_unavailable.load(Ordering::Acquire) && !request.query.trim().is_empty() {
            return Err("模拟 Everything 不可用（隔离联调）".into());
        }
        if let Some(page) = empty_query_page(&request) {
            return Ok(page);
        }
        let page = self.worker.search(request.clone())?;
        if page.items.len() > request.limit as usize || page.offset != request.offset {
            return Err("Everything 返回的分页数据不一致".into());
        }
        let items = page
            .items
            .into_iter()
            .map(|raw| validate_item(raw, &request.category))
            .collect::<Result<Vec<_>, _>>()?;
        let has_more = request
            .offset
            .checked_add(items.len() as u32)
            .map(|end| end < page.total)
            .unwrap_or(false);
        let mut results = self.results.lock();
        let items = items
            .into_iter()
            .map(|item| results.register(item))
            .collect();
        Ok(FileSearchPage {
            items,
            total: page.total,
            offset: request.offset,
            limit: request.limit,
            has_more,
            request_id: request.request_id,
            sort_applied: page.sort_applied,
        })
    }

    fn resolve(&self, id: &str) -> Result<SearchFileItem, String> {
        self.results.lock().resolve(id)
    }

    #[cfg(test)]
    pub(crate) fn set_test_unavailable(&self, unavailable: bool) {
        self.test_unavailable.store(unavailable, Ordering::Release);
    }

    fn icon(&self, id: &str, size: u32) -> Result<String, String> {
        if !(16..=256).contains(&size) {
            return Err("图标大小须在 16 到 256 之间".into());
        }
        let item = self.resolve(id)?;
        let key = (id.to_string(), size);
        if let Some(hit) = self.icons.lock().get(&key) {
            return Ok(hit);
        }
        let data = operations::icon(&item.path, size)?;
        self.icons.lock().insert(key, data.clone());
        Ok(data)
    }
}

impl Default for EverythingState {
    fn default() -> Self {
        Self::new()
    }
}

#[tauri::command]
pub fn refresh_quick_search(
    window: WebviewWindow,
    state: State<EverythingState>,
) -> Result<(), String> {
    if window.label() != "search" {
        return Err("此窗口无权刷新搜索".into());
    }
    state.refresh_desktop();
    Ok(())
}

fn empty_query_page(request: &FileSearchRequest) -> Option<FileSearchPage> {
    request.query.trim().is_empty().then(|| FileSearchPage {
        items: Vec::new(),
        total: 0,
        offset: request.offset,
        limit: request.limit,
        has_more: false,
        request_id: request.request_id,
        sort_applied: true,
    })
}

fn validate_item(raw: ipc::RawFile, category: &str) -> Result<SearchFileItem, String> {
    if raw.kind != category
        || raw.path.encode_utf16().count() > 32767
        || raw.path.chars().any(char::is_control)
        || raw.path.starts_with("\\\\.\\")
        || !std::path::Path::new(&raw.path).is_absolute()
    {
        return Err("Everything 返回了无效的文件路径或分类".into());
    }
    let path = std::path::Path::new(&raw.path);
    if path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err("Everything 返回的文件路径包含相对父目录".into());
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| raw.path.clone());
    let parent_path = path
        .parent()
        .map(|parent| parent.to_string_lossy().to_string())
        .unwrap_or_else(|| raw.path.clone());
    let extension = if category == "file" {
        path.extension()
            .map(|ext| ext.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    } else {
        String::new()
    };
    Ok(SearchFileItem {
        id: String::new(),
        name,
        path: raw.path,
        parent_path,
        kind: raw.kind,
        extension,
        size: raw.size,
        modified: raw.modified,
    })
}

fn authorize(window: &WebviewWindow, allow_settings: bool) -> Result<(), String> {
    if window.label() == "search" || (allow_settings && window.label() == "settings") {
        Ok(())
    } else {
        Err("此窗口无权访问文件搜索".into())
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
pub async fn get_everything_status(
    window: WebviewWindow,
    state: State<'_, EverythingState>,
) -> Result<EverythingStatus, String> {
    authorize(&window, true)?;
    let state = state.inner().clone();
    blocking(move || Ok(state.status())).await
}

#[tauri::command]
pub async fn search_everything(
    window: WebviewWindow,
    state: State<'_, EverythingState>,
    request: FileSearchRequest,
) -> Result<FileSearchPage, String> {
    authorize(&window, false)?;
    request.validate()?;
    let state = state.inner().clone();
    blocking(move || state.search(request)).await
}

#[tauri::command]
pub async fn open_search_file(
    window: WebviewWindow,
    state: State<'_, EverythingState>,
    id: String,
) -> Result<(), String> {
    authorize(&window, false)?;
    let item = state.resolve(&id)?;
    blocking(move || operations::open(&item.path)).await
}

#[tauri::command]
pub async fn reveal_search_file(
    window: WebviewWindow,
    state: State<'_, EverythingState>,
    id: String,
) -> Result<(), String> {
    authorize(&window, false)?;
    let item = state.resolve(&id)?;
    blocking(move || operations::reveal(&item.path, &item.parent_path)).await
}

#[tauri::command]
pub async fn copy_search_file_path(
    window: WebviewWindow,
    state: State<'_, EverythingState>,
    id: String,
) -> Result<(), String> {
    authorize(&window, false)?;
    let item = state.resolve(&id)?;
    let owner = window.hwnd().map_err(|error| error.to_string())?.0 as isize;
    blocking(move || operations::copy_path(&item.path, owner)).await
}

#[tauri::command]
pub async fn get_search_file_icon(
    window: WebviewWindow,
    state: State<'_, EverythingState>,
    id: String,
    size: u32,
) -> Result<String, String> {
    authorize(&window, false)?;
    let state = state.inner().clone();
    blocking(move || state.icon(&id, size)).await
}
