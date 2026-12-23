use super::*;

fn fixture() -> (GestureState, AppDirs) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join(".smoke-test")
        .join(format!("gesture-model-{}", uuid::Uuid::new_v4()));
    let dirs = AppDirs {
        config: root.join("config"),
        cache: root.join("cache"),
        logs: root.join("logs"),
    };
    std::fs::create_dir_all(&dirs.config).unwrap();
    (GestureState::load(&dirs), dirs)
}

fn points() -> Vec<GesturePoint> {
    vec![
        GesturePoint {
            x: -200.0,
            y: 80.0,
            t: 0,
        },
        GesturePoint {
            x: -150.0,
            y: 100.0,
            t: 100,
        },
        GesturePoint {
            x: -200.0,
            y: 160.0,
            t: 200,
        },
    ]
}

#[test]
fn defaults_are_independent_and_recording_is_ephemeral() {
    let (state, dirs) = fixture();
    assert!(!state.snapshot().enabled);
    assert_eq!(state.config().shortcut, "Ctrl+Alt+G");
    state.capture_started();
    assert!(state.snapshot().capturing);
    state.capture_finished(points(), 200);
    assert!(state.snapshot().last_capture.is_some());
    assert!(GestureState::load(&dirs).snapshot().last_capture.is_none());
    state.capture_started();
    assert!(state.snapshot().last_capture.is_none());
    state.capture_cancelled("已取消录制");
    assert!(!state.snapshot().capturing);
    assert!(state.snapshot().last_capture.is_none());
}

#[test]
fn recording_requires_current_capture_id_and_persists_named_trajectory() {
    let (state, dirs) = fixture();
    state.capture_finished(points(), 200);
    let capture = state.snapshot().last_capture.unwrap();
    assert!(state.save_template("stale", "C").is_err());
    assert!(state.save_template(&capture.id, "Chrome").is_err());
    let saved = state.save_template(&capture.id, "c").unwrap();
    assert_eq!(saved.templates.len(), 1);
    assert_eq!(saved.templates[0].label, "C");
    assert!(saved.last_capture.is_none());
    assert!(state.save_template(&capture.id, "C").is_err());
    let restored = GestureState::load(&dirs).snapshot();
    assert_eq!(restored.templates.len(), 1);
    assert_eq!(restored.templates[0].points, saved.templates[0].points);
    assert_eq!(restored.templates[0].duration_ms, 200);
    state.capture_finished(points(), 200);
    let id = state.snapshot().last_capture.unwrap().id;
    state.save_template(&id, "C").unwrap();
    assert_eq!(
        state.snapshot().templates.len(),
        1,
        "same label replaces its recording"
    );
}

#[test]
fn failed_write_keeps_capture_and_previous_settings_for_retry() {
    let (state, dirs) = fixture();
    state.capture_finished(points(), 200);
    let capture_id = state.snapshot().last_capture.unwrap().id;
    // 主目标为目录会阻止提交，不依赖临时文件命名，也不修改系统权限。
    std::fs::create_dir(dirs.config.join("gestures.json")).unwrap();
    assert!(state.save_template(&capture_id, "2").is_err());
    assert!(state.snapshot().templates.is_empty());
    assert_eq!(state.snapshot().last_capture.unwrap().id, capture_id);
    let next = GestureConfig {
        enabled: true,
        shortcut: "Ctrl+Alt+J".into(),
        templates: Vec::new(),
        ..Default::default()
    };
    assert!(state.commit_config(&next).is_err());
    assert!(!state.snapshot().enabled);
    assert_eq!(state.snapshot().shortcut, "Ctrl+Alt+G");
}

#[test]
fn stale_configuration_never_drops_saved_templates_and_backup_recovers() {
    let (state, dirs) = fixture();
    let mut stale = state.config();
    state.capture_finished(points(), 200);
    let id = state.snapshot().last_capture.unwrap().id;
    state.save_template(&id, "2").unwrap();
    stale.shortcut = " control + alt + j ".into();
    state.commit_config(&stale).unwrap();
    assert_eq!(state.config().templates.len(), 1);
    assert_eq!(state.config().shortcut, "Ctrl+Alt+J");
    std::fs::write(dirs.config.join("gestures.json"), "broken-json").unwrap();
    let restored = GestureState::load(&dirs).snapshot();
    assert_eq!(restored.templates.len(), 1);
    assert_eq!(restored.templates[0].label, "2");
}

#[test]
fn invalid_and_tiny_trajectories_never_become_recordings() {
    let (state, _) = fixture();
    for bad in [
        Vec::new(),
        vec![
            GesturePoint {
                x: 0.0,
                y: 0.0,
                t: 0,
            },
            GesturePoint {
                x: 1.0,
                y: 1.0,
                t: 1,
            },
        ],
        vec![
            GesturePoint {
                x: f64::NAN,
                y: 0.0,
                t: 0,
            },
            GesturePoint {
                x: 50.0,
                y: 0.0,
                t: 1,
            },
        ],
        vec![
            GesturePoint {
                x: 0.0,
                y: 0.0,
                t: 2,
            },
            GesturePoint {
                x: 50.0,
                y: 0.0,
                t: 1,
            },
        ],
        vec![
            GesturePoint {
                x: 0.0,
                y: 0.0,
                t: 0,
            },
            GesturePoint {
                x: 50.0,
                y: 0.0,
                t: 300,
            },
        ],
    ] {
        state.capture_started();
        state.capture_finished(bad, 200);
        assert!(!state.snapshot().capturing);
        assert!(state.snapshot().last_capture.is_none());
        assert!(state.snapshot().error.is_some());
    }
    assert!(validate_points(&points(), MAX_DURATION_MS + 1).is_err());
    assert!(validate_points(&vec![points()[0].clone(); MAX_POINTS + 1], 200).is_err());
}

#[test]
fn normalization_preserves_aspect_endpoints_and_bounds_storage() {
    let normalized = normalize_points(&points());
    assert_eq!(
        normalized[0],
        GesturePoint {
            x: 0.0,
            y: 0.0,
            t: 0
        }
    );
    assert_eq!(
        normalized[2],
        GesturePoint {
            x: 0.0,
            y: 1000.0,
            t: 200
        }
    );
    assert_eq!(normalized[1].x, 625.0);
    let many: Vec<_> = (0..4096)
        .map(|i| GesturePoint {
            x: i as f64,
            y: 0.0,
            t: i,
        })
        .collect();
    let bounded = normalize_points(&many);
    assert_eq!(bounded.len(), MAX_SAVED_POINTS);
    assert_eq!(bounded.first().unwrap().t, 0);
    assert_eq!(bounded.last().unwrap().t, 4095);
    assert_eq!(bounded.last().unwrap().x, 1000.0);
    assert!(bounded.iter().all(|p| p.y == 0.0));
}

#[test]
fn invalid_saved_shortcut_disables_capture_but_keeps_valid_templates() {
    let (state, dirs) = fixture();
    state.capture_finished(points(), 200);
    let id = state.snapshot().last_capture.unwrap().id;
    state.save_template(&id, "C").unwrap();
    let mut config = state.config();
    config.enabled = true;
    config.shortcut = "F12".into();
    store::atomic_save(
        &dirs.config.join("gestures.json"),
        &GestureFile { version: 1, config },
    )
    .unwrap();
    let restored = GestureState::load(&dirs).snapshot();
    assert!(!restored.enabled);
    assert_eq!(restored.templates.len(), 1);
    assert!(restored.error.is_some());
}

#[test]
fn escape_is_reserved_for_cancellation_at_every_configuration_boundary() {
    let (state, dirs) = fixture();
    assert!(parse_gesture_shortcut("Ctrl+Alt+Escape").is_err());
    assert!(crate::search_window::parse_shortcut("Ctrl+Alt+Escape").is_ok());
    let config = GestureConfig {
        enabled: true,
        shortcut: "Ctrl+Alt+Escape".into(),
        templates: Vec::new(),
        ..Default::default()
    };
    assert!(state.commit_config(&config).is_err());
    store::atomic_save(
        &dirs.config.join("gestures.json"),
        &GestureFile { version: 1, config },
    )
    .unwrap();
    assert!(!GestureState::load(&dirs).snapshot().enabled);
}

#[test]
fn recognition_is_attached_to_current_capture_and_calibration_survives_reload() {
    let (state, dirs) = fixture();
    let standard = state.snapshot().standard_templates;
    assert_eq!(standard.len(), 36);
    for name in ["A", "2", "0", "I", "9", "Z"] {
        let template = standard.iter().find(|entry| entry.label == name).unwrap();
        state.capture_started();
        state.capture_finished(template.points.clone(), 1000);
        let capture = state.snapshot().last_capture.unwrap();
        assert_eq!(capture.recognition.label.as_deref(), Some(name));
    }
    let template = standard.iter().find(|entry| entry.label == "C").unwrap();
    state.capture_finished(template.points.clone(), 1000);
    let id = state.snapshot().last_capture.unwrap().id;
    state.save_template(&id, "C").unwrap();
    let restored = GestureState::load(&dirs);
    restored.capture_finished(template.points.clone(), 1000);
    let recognized = restored.snapshot().last_capture.unwrap().recognition;
    assert_eq!(recognized.label.as_deref(), Some("C"));
    assert_eq!(recognized.candidates[0].source, "custom");
    restored.capture_cancelled("已取消录制");
    assert!(restored.snapshot().last_capture.is_none());
}

#[test]
fn bindings_and_auto_mode_persist_without_dropping_templates_and_unbind_restores() {
    let (state, dirs) = fixture();
    let stale = state.config();
    state.capture_finished(points(), 200);
    let id = state.snapshot().last_capture.unwrap().id;
    state.save_template(&id, "2").unwrap();
    state
        .set_binding(
            "c",
            Some(GestureBinding {
                app_id: "app-id".into(),
                app_name: "Example".into(),
            }),
        )
        .unwrap();
    state.set_auto_execute(true).unwrap();
    state.commit_config(&stale).unwrap();
    let restored = GestureState::load(&dirs).snapshot();
    assert!(restored.auto_execute);
    assert_eq!(restored.bindings["C"].app_id, "app-id");
    assert_eq!(restored.templates.len(), 1);
    assert!(state.set_binding("too-long", None).is_err());
    assert!(state
        .set_binding(
            "C",
            Some(GestureBinding {
                app_id: "".into(),
                app_name: "bad".into()
            })
        )
        .is_err());
    state.set_binding("C", None).unwrap();
    state.set_auto_execute(false).unwrap();
    let restored = GestureState::load(&dirs).snapshot();
    assert!(!restored.auto_execute);
    assert!(restored.bindings.is_empty());
    assert_eq!(restored.templates.len(), 1);
}

#[test]
fn failed_binding_or_auto_save_preserves_previous_config() {
    let (state, dirs) = fixture();
    std::fs::create_dir(dirs.config.join("gestures.json")).unwrap();
    assert!(state.set_auto_execute(true).is_err());
    assert!(state
        .set_binding(
            "C",
            Some(GestureBinding {
                app_id: "app-id".into(),
                app_name: "Example".into()
            })
        )
        .is_err());
    assert!(!state.snapshot().auto_execute);
    assert!(state.snapshot().bindings.is_empty());
}

#[test]
fn legacy_gesture_config_does_not_arm_automatic_actions() {
    let (state, dirs) = fixture();
    std::fs::write(
        dirs.config.join("gestures.json"),
        r#"{"version":1,"enabled":false,"shortcut":"Ctrl+Alt+G","templates":[]}"#,
    )
    .unwrap();
    let restored = GestureState::load(&dirs).snapshot();
    assert!(!restored.auto_execute);
    assert!(restored.bindings.is_empty());
    assert!(!state.snapshot().auto_execute);
}
