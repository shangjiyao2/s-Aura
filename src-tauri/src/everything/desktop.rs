//! 快速模式只枚举桌面顶层；不递归扫描磁盘，也不调用 Everything。
use super::{FileSearchRequest, SearchFileItem};
use std::os::windows::fs::MetadataExt;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_PublicDesktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
};

pub(super) fn collect() -> Result<Vec<SearchFileItem>, String> {
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for folder in [FOLDERID_Desktop, FOLDERID_PublicDesktop] {
        let raw = unsafe { SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None) }
            .map_err(|error| format!("读取桌面位置失败：{error}"))?;
        let parsed = unsafe { raw.to_string() };
        unsafe {
            CoTaskMemFree(Some(raw.as_ptr() as *const _));
        }
        let directory = PathBuf::from(parsed.map_err(|error| error.to_string())?);
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("读取桌面失败：{error}")),
        };
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            if items.len() >= 10000 {
                return Err("桌面条目超过快速搜索上限".into());
            }
            let path = entry.path();
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.file_attributes() & (0x2 | 0x4) != 0 {
                continue;
            }
            let path_text = path.to_string_lossy().to_string();
            if !seen.insert(path_text.to_lowercase()) {
                continue;
            }
            let folder = metadata.is_dir();
            items.push(SearchFileItem {
                id: String::new(),
                name: entry.file_name().to_string_lossy().to_string(),
                parent_path: directory.to_string_lossy().to_string(),
                path: path_text,
                kind: if folder { "folder" } else { "file" }.into(),
                extension: if folder {
                    String::new()
                } else {
                    path.extension()
                        .map(|ext| ext.to_string_lossy().to_lowercase())
                        .unwrap_or_default()
                },
                size: if folder { None } else { Some(metadata.len()) },
                modified: metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map(|time| time.as_millis().min(u64::MAX as u128) as u64),
            });
        }
    }
    Ok(items)
}

pub(super) fn select(
    items: &[SearchFileItem],
    request: &FileSearchRequest,
) -> (Vec<SearchFileItem>, u32) {
    let query = request.query.trim();
    let mut matched: Vec<_> = items
        .iter()
        .filter(|item| item.kind == request.category)
        .filter_map(|item| {
            super::matching::score(&item.name, &item.path, query).map(|score| (item.clone(), score))
        })
        .collect();
    matched.sort_by(|left, right| {
        let (a, ascore) = left;
        let (b, bscore) = right;
        let order = match request.sort.as_str() {
            "size" => b.size.cmp(&a.size),
            "modified" => b.modified.cmp(&a.modified),
            _ => std::cmp::Ordering::Equal,
        };
        order
            .then_with(|| ascore.cmp(bscore))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.path.cmp(&b.path))
    });
    let total = matched.len() as u32;
    (
        matched
            .into_iter()
            .map(|(item, _)| item)
            .skip(request.offset as usize)
            .take(request.limit as usize)
            .collect(),
        total,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(name: &str, kind: &str, size: Option<u64>) -> SearchFileItem {
        SearchFileItem {
            id: String::new(),
            name: name.into(),
            path: format!("C:\\Desktop\\{name}"),
            parent_path: "C:\\Desktop".into(),
            kind: kind.into(),
            extension: String::new(),
            size,
            modified: None,
        }
    }
    #[test]
    fn quick_search_filters_classes_paths_sort_and_pages() {
        let items = vec![
            item("报告.txt", "file", Some(10)),
            item("REPORT.pdf", "file", Some(20)),
            item("报告目录", "folder", None),
        ];
        let mut request = FileSearchRequest {
            scope: "quick".into(),
            query: "desktop".into(),
            category: "file".into(),
            offset: 0,
            limit: 1,
            sort: "size".into(),
            request_id: 1,
        };
        let (page, total) = select(&items, &request);
        assert_eq!(total, 2);
        assert_eq!(page[0].name, "REPORT.pdf");
        request.offset = 1;
        assert_eq!(select(&items, &request).0[0].name, "报告.txt");
        request.category = "folder".into();
        request.offset = 0;
        request.query = "报告".into();
        assert_eq!(select(&items, &request).1, 1);
        request.offset = 50;
        assert!(select(&items, &request).0.is_empty());
    }
    #[test]
    #[ignore = "reads user/public desktop directories without writing files"]
    fn real_desktop_collection_is_read_only() {
        let items = collect().unwrap();
        assert!(items
            .iter()
            .all(|item| std::path::Path::new(&item.path).is_absolute()));
    }
}
