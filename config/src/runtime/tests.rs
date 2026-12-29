use super::*;

#[test]
fn bridge_exposes_invoke_events_and_platform() {
    let script = bridge_script();
    assert!(script.contains("__ferronEmit"));
    assert!(script.contains("invoke, send, on, off, platform"));
    assert!(script.contains(std::env::consts::OS));
}

#[test]
fn context_menu_is_permitted_only_when_declared() {
    let security = SecurityConfig::default();
    assert!(is_permitted(&security, "menu.context", true, false));
    assert!(!is_permitted(&security, "menu.context", false, false));
    assert!(!is_permitted(&security, "shell.openExternal", true, false));
}

#[test]
fn context_menu_respects_custom_allowlist_and_app_handler() {
    let mut security = SecurityConfig::default();
    assert!(!is_permitted(&security, "menu.context", true, true));
    security.allowed_methods = vec!["app.info".into()];
    assert!(!is_permitted(&security, "menu.context", true, false));
    security.allowed_methods.push("menu.context".into());
    assert!(is_permitted(&security, "menu.context", true, true));
}

#[test]
fn new_window_methods_are_opt_in() {
    let security = SecurityConfig::default();
    for method in [
        "window.getAll",
        "window.fromId",
        "window.getBounds",
        "window.setBounds",
        "window.setPreventClose",
        "window.setProgressBar",
        "window.setOverlayIcon",
        "window.setFullScreen",
        "window.isFullScreen",
    ] {
        assert!(!is_permitted(&security, method, true, false), "{method}");
    }
}

#[test]
fn size_requires_positive_dimensions() {
    assert_eq!(
        parse_size(&json!({"width": 400, "height": 300})),
        Some((400, 300))
    );
    assert_eq!(parse_size(&json!({"width": 0, "height": 300})), None);
    assert_eq!(parse_size(&json!({"width": 400})), None);
}

#[test]
fn open_options_override_the_base_config() {
    let base = WindowConfig::default();
    let merged = merge_window_config(
        &base,
        &json!({"width": 300, "frame": false, "title": "Aux"}),
        None,
    )
    .unwrap();
    assert_eq!(merged.width, 300);
    assert!(!merged.frame);
    assert_eq!(merged.title.as_deref(), Some("Aux"));
    assert_eq!(merged.height, base.height);
    assert!(merge_window_config(&base, &json!({"width": "wide"}), None).is_err());
}

#[test]
fn open_options_cannot_enable_devtools() {
    let base = WindowConfig {
        devtools: false,
        ..WindowConfig::default()
    };
    let merged = merge_window_config(&base, &json!({"devtools": true}), None).unwrap();
    assert!(!merged.devtools);
}

#[test]
fn open_options_cannot_gain_host_powers() {
    let base = WindowConfig::default();
    let merged = merge_window_config(
        &base,
        &json!({"closable": false, "focusable": false, "persist_state": true,
            "kiosk": true, "opacity": 0, "movable": false, "fullscreenable": false}),
        Some(2),
    )
    .unwrap();
    assert!(merged.closable && merged.focusable && !merged.persist_state);
    assert!(!merged.kiosk && merged.movable && merged.fullscreenable);
    assert_eq!(merged.opacity, None);
    let params = json!({"preferences": {"preload": "x.js", "partition": "other"}});
    let merged = merge_window_config(&base, &params, Some(2)).unwrap();
    assert!(merged.preferences.preload.is_none() && merged.preferences.partition.is_none());
    for unknown in ["titleBarOverlay", "vibrancy"] {
        let params = json!({ unknown: true });
        assert!(
            merge_window_config(&base, &params, Some(2)).is_err(),
            "{unknown}"
        );
    }
}

#[test]
fn open_parent_is_limited_to_the_caller() {
    let base = WindowConfig::default();
    let open = |parent: Value| {
        merge_window_config(&base, &json!({ "parent": parent, "modal": true }), Some(2))
    };
    assert_eq!(open(json!("2")).unwrap().parent, Some(2));
    assert_eq!(open(json!(2)).unwrap().parent, Some(2));
    assert!(open(json!("1")).is_err());
    assert!(open(json!("x")).is_err());
}

#[test]
fn typed_window_options_exist_in_the_config() {
    // Only the Ferron repository has this file; a created project skips the check.
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../template/ferron.d.ts");
    let Ok(types) = std::fs::read_to_string(path) else {
        return;
    };
    let types = types.replace('\r', "");
    let body = types
        .split_once("interface FerronWindowOptions {\n")
        .and_then(|(_, rest)| rest.split_once("\n}"))
        .unwrap()
        .0;
    let known = serde_json::to_value(WindowConfig::default()).unwrap();
    let names: Vec<_> = body
        .lines()
        .filter_map(|line| line.trim().split_once("?:"))
        .map(|(name, _)| name)
        .collect();
    assert!(names.contains(&"always_on_top"));
    for name in names {
        assert!(known.get(name).is_some(), "{name}");
    }
}

#[test]
fn navigation_is_limited_to_the_app_origin() {
    let allowed = |url| web::is_app_url(url, None);
    assert!(allowed("ferron://app/index.html"));
    assert!(allowed("http://ferron.localhost/"));
    assert!(!allowed("http://127.0.0.1:3000/"));
    assert!(!allowed("https://evil.com/"));
    assert!(!allowed("ferron://app.evil.com/"));
    assert!(!allowed("http://ferron.localhost.evil.com/"));
    assert!(!allowed("http://ferron.localhost@evil.com/"));
}

#[test]
fn protocol_blocks_traversal_and_sets_csp() {
    let dir = tempfile::tempdir().unwrap();
    let html = dir.path().join("index.html");
    std::fs::write(&html, "ok").unwrap();
    let ok = protocol_response(
        dir.path(),
        &html,
        "default-src 'self'",
        "GET",
        "ferron://app/",
    );
    assert_eq!(ok.status(), 200);
    assert!(ok.headers().contains_key("Content-Security-Policy"));
    let bad = protocol_response(dir.path(), &html, "x", "GET", "ferron://app/../secret");
    assert_eq!(bad.status(), 403);
    for uri in [
        "ferron://app/%2e%2e/secret",
        "ferron://app/..%2fsecret",
        "ferron://app/a/../../secret",
        "ferron://app/..%5csecret",
        "ferron://app/C:/Windows/win.ini",
    ] {
        let r = protocol_response(dir.path(), &html, "x", "GET", uri);
        assert_eq!(r.status(), 403, "{uri}");
    }
    let post = protocol_response(dir.path(), &html, "x", "POST", "ferron://app/");
    assert_eq!(post.status(), 405);
}
