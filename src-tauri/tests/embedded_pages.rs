// 直接检查真实 Tauri 上下文，避免只验证 EXE 能启动却没有内嵌页面。
#[cfg(feature = "custom-protocol")]
#[test]
fn production_pages_and_referenced_assets_are_embedded() {
    assert!(!tauri::is_dev(), "portable builds must use embedded pages");
    let context: tauri::Context<tauri::Wry> = tauri::generate_context!();
    for page in ["settings.html", "onboarding.html", "fence.html", "search.html"] {
        let content = context.assets().get(&page.into()).expect(page);
        let html = std::str::from_utf8(&content).expect("HTML must be UTF-8");
        assert!(html.contains(r#"id="root""#), "missing React root: {page}");
        let resources: Vec<_> = html
            .split('"')
            .filter(|value| value.starts_with("/assets/"))
            .collect();
        assert!(!resources.is_empty(), "missing bundled resources: {page}");
        for resource in resources {
            let asset = context.assets().get(&resource.into()).expect(resource);
            assert!(!asset.is_empty(), "empty bundled resource: {resource}");
        }
    }
}
