//! Frozen public-surface check for the contribute module (Wave 1 Track 1C):
//! the exact names Track 1D compiles against must resolve from OUTSIDE the
//! crate through the root re-exports. No processes, no network, no
//! `~/.katrain` writes (the engine constructor fails on exe resolution before
//! any file is touched).

use kata_core::ContributeConfig;

#[test]
fn frozen_contribute_surface_resolves() {
    // constants
    assert!(!kata_engine::EMBEDDED_CONTRIBUTE_CONFIG.is_empty());
    assert!(kata_engine::EMBEDDED_CONTRIBUTE_CONFIG.contains("logGamesAsJson = true"));
    assert_eq!(kata_engine::CONTRIBUTE_DEFAULT_MAX_GAMES, 8);
    assert_eq!(kata_engine::CONTRIBUTE_SHOW_RESULT_TIME, 5.0);
    assert_eq!(kata_engine::CONTRIBUTE_GIVE_UP_AFTER, 120.0);

    // pure functions through the root re-exports
    let argv: Vec<String> = [
        "katago".to_string(),
        "contribute".to_string(),
        "-override-config".to_string(),
        "username=u,password=secret".to_string(),
    ]
    .to_vec();
    let sanitized = kata_engine::sanitize_contribute_command(&argv);
    assert!(sanitized.contains("password=***"), "got: {sanitized}");
    assert!(!sanitized.contains("secret"));
    assert!(kata_engine::classify_contribute_stderr("Server returned error: x").is_some());
    assert!(kata_engine::parse_contribute_game(r#"{"id":"Q1"}"#).is_none());

    // P0 credential hardening: literal redaction helper is public
    assert_eq!(
        kata_engine::contribute::redact_secret("pw=foo,bar!", "foo,bar"),
        "pw=***!"
    );
    let redacted = kata_engine::contribute::sanitize_contribute_event(
        kata_engine::ContributeEvent::StderrLine("echo foo,bar".into()),
        "foo,bar",
    );
    assert!(
        matches!(redacted, kata_engine::ContributeEvent::StderrLine(ref m) if m == "echo ***"),
        "got: {redacted:?}"
    );

    // event enum + game info struct + sink type are constructible
    let event: kata_engine::ContributeEvent = kata_engine::ContributeEvent::Paused(true);
    assert!(matches!(event, kata_engine::ContributeEvent::Paused(true)));
    let info = kata_engine::ContributeGameInfo::default();
    assert!(info.game_id.is_empty());
    assert!(info.moves.is_empty());
    let sink: kata_engine::ContributeEventSink =
        std::sync::Arc::new(|_e: kata_engine::ContributeEvent| {});
    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink_capture = std::sync::Arc::clone(&captured);
    let _typed: kata_engine::ContributeEventSink =
        std::sync::Arc::new(move |e: kata_engine::ContributeEvent| {
            if let kata_engine::ContributeEvent::StderrLine(m) = e {
                sink_capture.lock().unwrap().push(m);
            }
        });

    // engine constructor: missing exe → explicit error, nothing spawned
    let result = kata_engine::KataGoContributeEngine::new(
        &ContributeConfig {
            katago: "/definitely/not/here/katago".into(),
            ..ContributeConfig::default()
        },
        std::path::Path::new("/tmp"),
        sink,
    );
    match result {
        Err(kata_engine::EngineError::ExecutableNotFound(_)) => {}
        Err(other) => panic!("expected ExecutableNotFound, got: {other:?}"),
        Ok(_) => panic!("missing executable must not construct an engine"),
    }
    // argv builder re-export exists with the frozen signature; P0 shape: the
    // credentials travel in a second -config file, never in the argv
    let argv = kata_engine::build_contribute_argv(
        &ContributeConfig::default(),
        std::path::Path::new("/tmp"),
        std::path::Path::new("/fake/katago"),
        std::path::Path::new("/tmp/contribute_config.cfg"),
    );
    assert_eq!(argv.len(), 8);
    assert_eq!(argv[1], "contribute");
    assert_eq!(argv[4], "-config");
    assert_eq!(
        argv[5], "/tmp/contribute_credentials.cfg",
        "second config is the credentials file: {argv:?}"
    );
    assert!(
        !argv.iter().any(|a| a.contains("password")),
        "argv must be secret-free: {argv:?}"
    );
}
