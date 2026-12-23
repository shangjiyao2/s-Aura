use super::*;

fn entry(name: &str, source: &str, arguments: &str, directory: &str) -> CatalogEntry {
    CatalogEntry::new(
        name.into(),
        source,
        "C:\\Apps\\Editor.exe".into(),
        LaunchTarget::File {
            path: "C:\\Apps\\Editor.exe".into(),
        },
        desktop_identity("C:\\Apps\\Editor.exe", arguments, directory),
    )
}

fn inner(entries: Vec<CatalogEntry>) -> LauncherInner {
    LauncherInner {
        preferences: Preferences::default(),
        catalog: entries,
        ready: true,
        refreshing: true,
        error: None,
        in_flight: HashSet::new(),
        icons: IconCache::default(),
    }
}

#[test]
fn desktop_shortcut_source_is_valid_and_yields_to_start_menu_entry() {
    assert!(entry("钉钉", "desktop", "", "").valid());
    let desktop = entry("钉钉", "desktop", "", "");
    let start_menu = entry("DingTalk", "startMenu", "", "");
    let apps = deduplicate(vec![desktop, start_menu]);
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].source, "startMenu");
    assert_eq!(apps[0].name, "DingTalk");
    assert_eq!(apps[0].alternate_names, ["钉钉"]);
}

#[test]
fn deduplication_preserves_profiles_and_working_directories() {
    let apps = deduplicate(vec![
        entry("Editor", "startMenu", "", ""),
        entry("Editor duplicate", "windows", "", ""),
        entry("Editor Work", "startMenu", "--profile Work", ""),
        entry("Editor Personal", "startMenu", "--profile work", ""),
        entry("Editor Project", "custom", "", "C:\\Project"),
    ]);
    assert_eq!(apps.len(), 4);
    let default = apps.iter().find(|entry| entry.name == "Editor").unwrap();
    assert_eq!(default.source, "startMenu");
    assert_eq!(default.alternate_names, ["Editor duplicate"]);
}

fn projection(name: &str, arguments: &str) -> CatalogEntry {
    let mut projection = entry(name, "windows", arguments, "");
    projection.directory_unknown = true;
    projection
}

#[test]
fn apps_folder_projection_merges_into_authoritative_shortcut_with_directory() {
    let shortcut = entry("Editor shortcut", "startMenu", "", "C:\\Apps");
    let apps = deduplicate(vec![
        projection("Editor friendly name", ""),
        shortcut.clone(),
    ]);
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].id, shortcut.id);
    assert_eq!(apps[0].source, "startMenu");
    assert!(!apps[0].directory_unknown);
    assert_eq!(apps[0].alternate_names, ["Editor friendly name"]);
}

#[test]
fn projection_suppression_preserves_all_known_directories_and_profiles() {
    let first = entry("Editor first", "startMenu", "--profile Work", "C:\\First");
    let second = entry("Editor second", "windows", "--profile Work", "C:\\Second");
    let personal = entry(
        "Editor personal",
        "custom",
        "--profile Personal",
        "C:\\First",
    );
    let apps = deduplicate(vec![
        first.clone(),
        projection("Friendly Editor", "--profile Work"),
        second.clone(),
        personal.clone(),
    ]);
    assert_eq!(apps.len(), 3);
    for id in [&first.id, &second.id] {
        let application = apps
            .iter()
            .find(|application| application.id == *id)
            .unwrap();
        assert!(!application.directory_unknown);
        assert!(application
            .alternate_names
            .contains(&"Friendly Editor".to_string()));
    }
    let personal = apps
        .iter()
        .find(|application| application.id == personal.id)
        .unwrap();
    assert!(!personal
        .alternate_names
        .contains(&"Friendly Editor".to_string()));
}

#[test]
fn unmatched_projection_is_retained_and_arguments_are_not_case_folded() {
    let projection = projection("Editor system", "--profile Work");
    let shortcut = entry("Editor shortcut", "startMenu", "--profile work", "C:\\Apps");
    let apps = deduplicate(vec![projection.clone(), shortcut]);
    assert_eq!(apps.len(), 2);
    assert!(apps
        .iter()
        .any(|entry| entry.id == projection.id && entry.directory_unknown));
    let only_projection = deduplicate(vec![projection]);
    assert_eq!(only_projection.len(), 1);
    assert!(only_projection[0].directory_unknown);
}

#[test]
fn identity_is_stable_and_unambiguous() {
    assert_eq!(
        desktop_identity("C:/Apps/EDITOR.exe", "--Profile Work", "C:/Workspace"),
        desktop_identity("c:\\apps\\editor.exe", "--Profile Work", "c:\\workspace")
    );
    assert_ne!(
        desktop_identity("C:\\App.exe", "x:y", "z"),
        desktop_identity("C:\\App.exe", "x", "y:z")
    );
    let identity = desktop_identity("c:\\apps\\editor.exe", "", "");
    assert_eq!(stable_id(&identity), stable_id(&identity));
    assert_ne!(
        stable_id(&identity),
        stable_id(&packaged_identity("Vendor_App!One"))
    );
    assert_ne!(
        packaged_identity("Vendor_App!One"),
        packaged_identity("Vendor_App!Two")
    );
}

#[test]
fn aliases_are_bounded_trimmed_and_deduplicated() {
    assert_eq!(
        normalize_aliases(vec![
            "  IDE  ".into(),
            "ide".into(),
            "编辑器".into(),
            "".into()
        ])
        .unwrap(),
        ["IDE", "编辑器"]
    );
    assert!(normalize_aliases(vec!["a".repeat(81)]).is_err());
    assert!(normalize_aliases(vec!["bad\nname".into()]).is_err());
    assert!(normalize_aliases(vec!["alias".into(); 17]).is_err());
}

#[test]
fn snapshot_overlay_retains_preferences_after_catalog_rebuild() {
    let application = entry("Editor", "startMenu", "", "");
    let mut state = inner(vec![application.clone()]);
    state.preferences.apps.insert(
        application.id.clone(),
        AppPreference {
            aliases: vec!["IDE".into()],
            pinned: true,
            hidden: true,
            last_used: 1234,
            launch_count: 7,
            ..Default::default()
        },
    );
    state.catalog = deduplicate(vec![entry("Editor renamed", "startMenu", "", "")]);
    let snapshot = snapshot(&state);
    assert_eq!(snapshot.apps[0].name, "Editor renamed");
    assert!(snapshot.apps[0].pinned && snapshot.apps[0].hidden);
    assert_eq!(snapshot.apps[0].aliases, ["IDE"]);
    assert_eq!(snapshot.apps[0].last_used, 1234);
    assert_eq!(snapshot.apps[0].launch_count, 7);
}

#[test]
fn collection_failure_keeps_prior_catalog_and_preferences() {
    let application = entry("Editor", "startMenu", "", "");
    let mut state = inner(vec![application.clone()]);
    state.preferences.apps.insert(
        application.id.clone(),
        AppPreference {
            pinned: true,
            ..Default::default()
        },
    );
    let state = LauncherState {
        inner: Arc::new(Mutex::new(state)),
        preferences_path: PathBuf::new(),
        cache_path: PathBuf::new(),
    };
    let snapshot = state.finish_refresh(Err("source unavailable".into()));
    assert!(snapshot.ready && !snapshot.refreshing);
    assert_eq!(snapshot.error.as_deref(), Some("source unavailable"));
    assert_eq!(snapshot.apps[0].id, application.id);
    assert!(snapshot.apps[0].pinned);
}

#[test]
fn launch_history_records_only_the_explicit_success_step_and_saturates() {
    let mut preference = AppPreference::default();
    assert_eq!(preference.launch_count, 0);
    record_launch(&mut preference, 2345);
    assert_eq!((preference.launch_count, preference.last_used), (1, 2345));
    preference.launch_count = u64::MAX;
    record_launch(&mut preference, 3456);
    assert_eq!(
        (preference.launch_count, preference.last_used),
        (u64::MAX, 3456)
    );
}

#[test]
fn cache_round_trip_preserves_launch_targets_and_rejects_bad_identity() {
    let application = entry("Editor", "startMenu", "--profile Work", "C:\\Project");
    let cache = CatalogCache {
        version: SCHEMA_VERSION,
        apps: vec![application.clone()],
    };
    let encoded = serde_json::to_string(&cache).unwrap();
    let decoded: CatalogCache = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded.version, SCHEMA_VERSION);
    assert!(decoded.apps[0].valid());
    assert!(
        matches!(&decoded.apps[0].target, LaunchTarget::File { path } if path == "C:\\Apps\\Editor.exe")
    );
    let mut invalid = application;
    invalid.id = "arbitrary".into();
    assert!(deduplicate(vec![invalid]).is_empty());
}

#[test]
fn icon_cache_has_bounded_entries_and_lru_eviction() {
    let mut cache = IconCache::default();
    for index in 0..ICON_ENTRIES {
        cache.insert((index.to_string(), 48), "icon".into());
    }
    assert_eq!(cache.get(&("0".into(), 48)), Some("icon".into()));
    cache.insert(("new".into(), 48), "icon".into());
    assert_eq!(cache.values.len(), ICON_ENTRIES);
    assert!(cache.get(&("0".into(), 48)).is_some());
    assert!(cache.get(&("1".into(), 48)).is_none());
    let bytes = cache.bytes;
    cache.insert(("oversized".into(), 256), "x".repeat(ICON_BYTES / 4 + 1));
    assert_eq!(cache.bytes, bytes);
    for index in 0..10 {
        cache.insert((format!("large-{index}"), 256), "x".repeat(ICON_BYTES / 4));
    }
    assert!(cache.bytes <= ICON_BYTES);
}

#[test]
fn pin_order_follows_insertion_and_repin_appends() {
    let first = entry("Zed", "startMenu", "--profile First", "");
    let second = entry("Alpha", "startMenu", "--profile Second", "");
    let mut state = inner(deduplicate(vec![first.clone(), second.clone()]));
    set_pinned(&mut state.preferences, &first.id, true);
    set_pinned(&mut state.preferences, &second.id, true);
    assert_eq!(
        snapshot(&state)
            .apps
            .iter()
            .map(|app| app.name.as_str())
            .collect::<Vec<_>>(),
        ["Zed", "Alpha"]
    );
    set_pinned(&mut state.preferences, &first.id, false);
    set_pinned(&mut state.preferences, &first.id, true);
    assert_eq!(
        snapshot(&state)
            .apps
            .iter()
            .map(|app| app.name.as_str())
            .collect::<Vec<_>>(),
        ["Alpha", "Zed"]
    );
    set_pinned(&mut state.preferences, &second.id, true);
    assert_eq!(snapshot(&state).apps[0].name, "Alpha");
    let preferences: Preferences =
        serde_json::from_str(&serde_json::to_string(&state.preferences).unwrap()).unwrap();
    state.preferences = preferences;
    assert_eq!(snapshot(&state).apps[0].name, "Alpha");
}

#[test]
fn duplicate_in_flight_launch_is_rejected_without_system_launch() {
    let application = entry("Editor", "startMenu", "", "");
    let mut state = inner(vec![application.clone()]);
    state.in_flight.insert(application.id.clone());
    let state = LauncherState {
        inner: Arc::new(Mutex::new(state)),
        preferences_path: PathBuf::new(),
        cache_path: PathBuf::new(),
    };
    assert_eq!(state.launch(&application.id).unwrap_err(), "该应用正在启动");
    assert_eq!(state.snapshot().apps[0].launch_count, 0);
    assert!(state.launch("unknown").is_err());
}

#[test]
fn accepted_launch_keeps_history_when_persistence_fails() {
    let application = entry("Editor", "startMenu", "", "");
    let mut state = inner(vec![application.clone()]);
    let saves = std::cell::Cell::new(0);
    finish_launch_record(&mut state, &application.id, 4567, |preferences| {
        saves.set(saves.get() + 1);
        assert_eq!(preferences.apps[&application.id].launch_count, 1);
        Err("disk unavailable".into())
    });
    assert_eq!(saves.get(), 1);
    let snapshot = snapshot(&state);
    assert_eq!(
        (snapshot.apps[0].launch_count, snapshot.apps[0].last_used),
        (1, 4567)
    );
    assert!(snapshot.error.unwrap().contains("应用已启动"));
}

#[test]
#[ignore = "requires an isolated EXE/LNK fixture; metadata inspection only"]
fn inspect_isolated_shortcut_fixture() {
    let shortcut = std::env::var("SAURA_LAUNCHER_SMOKE_SHORTCUT").expect("fixture shortcut path");
    let executable = std::env::var("SAURA_LAUNCHER_SMOKE_TARGET").expect("fixture EXE path");
    let arguments = std::env::var("SAURA_LAUNCHER_SMOKE_ARGUMENTS").expect("fixture arguments");
    let directory =
        std::env::var("SAURA_LAUNCHER_SMOKE_WORKDIR").expect("fixture working directory");
    let entry =
        windows::test_file_entry(std::path::Path::new(&shortcut)).expect("shortcut metadata");
    assert_eq!(
        entry.identity,
        desktop_identity(&executable, &arguments, &directory)
    );
    assert!(matches!(entry.target, LaunchTarget::File { path } if path == shortcut));
    assert_eq!(entry.source, "custom");
}
