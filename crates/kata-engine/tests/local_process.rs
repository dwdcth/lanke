//! End-to-end test of `LocalProcessTransport` through the `create_engine` factory using a
//! scripted fake "katago" (a POSIX shell script). No real katago binary is required.
//!
//! The script answers the first query with a valid analysis JSON line and then keeps reading
//! stdin until the transport kills it — exercising spawn, stdout/stderr pumping, stdin writing
//! and clean child shutdown (no zombie).

#![cfg(unix)]

use kata_core::{BoardSize, Color, EngineConfig, GameTree, Move, NodeId, Ruleset};
use kata_engine::events::{EngineEvent, EngineEventSink};
use kata_engine::protocol::QueryOptions;
use kata_engine::traits::AnalysisEngine;
use kata_engine::{AnalysisClient, LocalProcessTransport, create_engine};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(10);

/// Fake engine: answers the first query, then idles until stdin closes.
const SCRIPT: &str = r#"#!/bin/sh
IFS= read -r line
printf '{"id":"QUERY:1","isDuringSearch":false,"turnNumber":1,"rootInfo":{"currentPlayer":"B","scoreLead":1.25,"winrate":0.51,"visits":3},"moveInfos":[{"move":"C3","visits":2,"order":0,"winrate":0.55,"scoreLead":1.5,"pv":["C3"]}]}\n'
printf 'fake engine ready\n' >&2
while IFS= read -r line; do :; done
"#;

fn write_fake_engine_script(tag: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!(
        "kata-engine-localproc-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let script = dir.join("fake-katago.sh");
    std::fs::write(&script, SCRIPT).expect("write script");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    script
}

fn custom_config(script: &Path) -> EngineConfig {
    EngineConfig {
        backend: "custom".into(),
        altcommand: script.to_string_lossy().into_owned(),
        ..EngineConfig::default()
    }
}

fn tree_one_move() -> (GameTree, NodeId) {
    let mut tree = GameTree::new(BoardSize::square(9), 6.5, Ruleset::Japanese);
    let node = tree.play_child(tree.root, Move::play(Color::Black, 4, 4));
    (tree, node)
}

#[test]
fn custom_backend_engine_round_trip() {
    let script = write_fake_engine_script("roundtrip");
    let (tx, rx) = channel::<EngineEvent>();

    let engine = create_engine(
        &custom_config(&script),
        Arc::new(move |ev| {
            let _ = tx.send(ev);
        }),
    )
    .expect("engine starts");
    let (tree, node) = tree_one_move();
    let id = engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .expect("request");

    let mut result: Option<Box<kata_core::AnalysisResponse>> = None;
    let mut stderr_ok = false;
    let mut remaining_zero = false;
    while result.is_none() || !stderr_ok || !remaining_zero {
        match rx.recv_timeout(WAIT).expect("event within timeout") {
            EngineEvent::AnalysisResult {
                query_id, response, ..
            } => {
                assert_eq!(query_id, id);
                assert_eq!(query_id.0, "QUERY:1");
                result = Some(response);
            }
            EngineEvent::StderrLine(line) => {
                assert!(line.contains("fake engine ready"), "stderr: {line}");
                stderr_ok = true;
            }
            EngineEvent::QueriesRemaining(0) => remaining_zero = true,
            EngineEvent::StatusChanged { .. } | EngineEvent::QueriesRemaining(_) => {}
            other => panic!("unexpected event: {other:?}"),
        }
    }
    let response = result.expect("analysis result");
    assert_eq!(response.root_info.as_ref().unwrap().visits, 3);
    assert_eq!(response.move_infos.len(), 1);
    engine.shutdown();
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}

#[test]
fn transport_from_config_rejects_missing_executable() {
    let config = EngineConfig {
        katago: "/nonexistent/path/to/katago".into(),
        ..EngineConfig::default()
    };
    assert!(matches!(
        LocalProcessTransport::from_config(&config),
        Err(kata_engine::EngineError::ExecutableNotFound(_))
    ));
}

#[test]
fn dropping_the_client_kills_the_child_and_restarts_cleanly() {
    let script = write_fake_engine_script("dropkill");
    let sink = |tx: std::sync::mpsc::Sender<EngineEvent>| -> EngineEventSink {
        Arc::new(move |ev| {
            let _ = tx.send(ev);
        })
    };

    {
        let (tx, rx) = channel::<EngineEvent>();
        let engine = create_engine(&custom_config(&script), sink(tx)).expect("engine starts");
        let (tree, node) = tree_one_move();
        let _ = engine
            .request_analysis(&tree, node, QueryOptions::standard(), None)
            .expect("request");
        // Wait until the child has answered so it is genuinely running.
        loop {
            match rx.recv_timeout(WAIT).expect("event") {
                EngineEvent::AnalysisResult { .. } => break,
                EngineEvent::StatusChanged { .. }
                | EngineEvent::QueriesRemaining(_)
                | EngineEvent::StderrLine(_) => {}
                other => panic!("unexpected event: {other:?}"),
            }
        }
        drop(engine); // Drop must stop the transport (kill + reap) — no zombie.
    }

    // A fresh engine over the same script starts and stops cleanly afterwards.
    {
        let (tx, _rx) = channel::<EngineEvent>();
        let transport = LocalProcessTransport::from_config(&custom_config(&script)).expect("t2");
        let client = AnalysisClient::start(custom_config(&script), Box::new(transport), sink(tx))
            .expect("second client");
        client.shutdown();
    }
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}
