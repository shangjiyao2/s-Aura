use super::*;

#[test]
fn quick_scope_does_not_require_everything_and_returns_registered_ids() {
    let state=EverythingState::new();state.set_test_unavailable(true);
    *state.desktop.lock()=Some((std::time::Instant::now(),vec![item(0),item(1)]));
    let mut query=request();query.query="File".into();query.scope="quick".into();
    let page=state.search(query.clone()).unwrap();assert_eq!(page.total,2);assert!(!page.items[0].id.is_empty());
    query.scope="all".into();assert!(state.search(query).is_err());state.shutdown();
}

#[test]
fn isolated_unavailable_transport_keeps_empty_search_bounded() {
    let state = EverythingState::new();
    state.set_test_unavailable(true);
    assert!(!state.status().available);
    assert!(state.search(request()).is_err());
    let mut empty = request();
    empty.query = "  ".into();
    assert_eq!(state.search(empty).unwrap().total, 0);
    state.shutdown();
}

fn request() -> FileSearchRequest {
    FileSearchRequest {
        scope: "all".into(),
        query: "readme".into(),
        category: "file".into(),
        offset: 0,
        limit: 50,
        sort: "name".into(),
        request_id: 1,
    }
}

#[test]
fn invalid_requests_are_rejected_before_ipc() {
    let mut request = request();
    assert!(request.validate().is_ok());
    request.query = "a\0b".into();
    assert!(request.validate().is_err());
    request.query = "x".repeat(1025);
    assert!(request.validate().is_err());
    request.query.clear();
    request.limit = 0;
    assert!(request.validate().is_err());
    request.limit = 101;
    assert!(request.validate().is_err());
    request.limit = 100;
    request.offset = u32::MAX;
    assert!(request.validate().is_err());
    request.offset = 0;
    request.category = "application".into();
    assert!(request.validate().is_err());
    request.category = "folder".into();
    request.sort = "random".into();
    assert!(request.validate().is_err());
}

fn item(index: usize) -> SearchFileItem {
    SearchFileItem {
        id: String::new(),
        name: format!("File{index}.txt"),
        path: format!("C:\\Files\\File{index}.txt"),
        parent_path: "C:\\Files".into(),
        kind: "file".into(),
        extension: "txt".into(),
        size: None,
        modified: None,
    }
}

#[test]
fn registry_ids_are_opaque_and_unknown_paths_cannot_be_used_as_ids() {
    let mut registry = ResultRegistry::default();
    let registered = registry.register(item(0));
    assert!(!registered.id.contains("Files"));
    assert_eq!(
        registry.resolve(&registered.id).unwrap().path,
        registered.path
    );
    assert!(registry.resolve(&registered.path).is_err());
    assert!(registry.resolve("unknown-id").is_err());
    assert_eq!(registry.register(item(0)).id, registered.id);
}

#[test]
fn registry_is_bounded_and_resolving_refreshes_lru_order() {
    let mut registry = ResultRegistry::default();
    let first = registry.register(item(0));
    let second = registry.register(item(1));
    for index in 2..MAX_RESULTS {
        registry.register(item(index));
    }
    registry.resolve(&first.id).unwrap();
    registry.register(item(MAX_RESULTS));
    assert_eq!(registry.entries.len(), MAX_RESULTS);
    assert_eq!(registry.paths.len(), MAX_RESULTS);
    assert!(registry.resolve(&first.id).is_ok());
    assert!(registry.resolve(&second.id).is_err());
}

#[test]
fn file_item_validation_rejects_category_relative_path_and_device_path() {
    let raw = |path: &str, kind: &str| ipc::RawFile {
        path: path.into(),
        kind: kind.into(),
        size: None,
        modified: None,
    };
    assert!(validate_item(raw("C:\\Folder", "folder"), "file").is_err());
    assert!(validate_item(raw("relative.txt", "file"), "file").is_err());
    assert!(validate_item(raw("C:\\Folder\\..\\file.txt", "file"), "file").is_err());
    assert!(validate_item(raw("\\\\.\\pipe\\name", "file"), "file").is_err());
    let item = validate_item(raw("C:\\Files\\Report.PDF", "file"), "file").unwrap();
    assert_eq!(
        (
            item.name.as_str(),
            item.parent_path.as_str(),
            item.extension.as_str()
        ),
        ("Report.PDF", "C:\\Files", "pdf")
    );
    assert_eq!((item.size, item.modified), (None, None));
    let root = validate_item(raw("C:\\", "folder"), "folder").unwrap();
    assert_eq!(
        (
            root.path.as_str(),
            root.parent_path.as_str(),
            root.kind.as_str()
        ),
        ("C:\\", "C:\\", "folder")
    );
    assert!(validate_item(raw("C:", "folder"), "folder").is_err());
}

#[test]
fn empty_queries_return_empty_page_without_an_ipc_worker() {
    for query in ["", "   ", "\u{2003}"] {
        let mut request = request();
        request.query = query.into();
        request.offset = 9;
        request.request_id = 88;
        request.validate().unwrap();
        let page = empty_query_page(&request).unwrap();
        assert_eq!(
            (page.total, page.offset, page.limit, page.request_id),
            (0, 9, 50, 88)
        );
        assert!(page.items.is_empty() && !page.has_more && page.sort_applied);
    }
    let request = request();
    assert!(empty_query_page(&request).is_none());
}

#[test]
#[ignore = "requires local Everything 1.4.1+; read-only file/folder queries"]
fn real_everything_read_only_pagination() {
    let state = EverythingState::new();
    let status = state.status();
    assert!(status.available, "{:?}", status.error);
    assert!(status.version.is_some());
    let path = std::env::var("SAURA_EVERYTHING_SMOKE_PATH").unwrap_or_else(|_| {
        std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .to_string()
    });
    for category in ["file", "folder"] {
        let mut page_request = request();
        page_request.query = path.clone();
        page_request.category = category.into();
        page_request.limit = 2;
        let first = state.search(page_request.clone()).unwrap();
        assert!(
            first.total > 0 && !first.items.is_empty(),
            "no indexed {category} inside {path}"
        );
        assert!(first.items.len() <= 2);
        assert!(first.items.iter().all(|item| item.kind == category));
        assert!(first.items.iter().all(|item| !item.id.contains('\\')));
        page_request.offset = 2;
        page_request.request_id = 2;
        let second = state.search(page_request).unwrap();
        assert_eq!((second.offset, second.limit, second.request_id), (2, 2, 2));
        assert!(second.items.len() <= 2 && second.items.iter().all(|item| item.kind == category));
        let mut far = request();
        far.query = path.clone();
        far.category = category.into();
        far.offset = 999999;
        far.limit = 2;
        let empty = state.search(far).unwrap();
        assert!(empty.items.is_empty() && !empty.has_more);
        if category == "file" {
            let name = first.items[0].name.clone();
            let mut by_name = request();
            by_name.query = name.clone();
            by_name.limit = 2;
            let page = state.search(by_name).unwrap();
            assert!(!page.items.is_empty());
            assert!(page
                .items
                .iter()
                .all(|item| item.path.to_lowercase().contains(&name.to_lowercase())));
        }
    }
    state.shutdown();
}
