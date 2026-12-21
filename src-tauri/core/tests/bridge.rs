//! Replaces scripts/dev/bridge-restart.cjs (R1): after restart() exactly 1 collector runs,
//! after stop() none; commands reach the collector and an unexpected exit reconnects.
//! Linux only (spawns `node <script>` directly, as the bridge does off Windows).
#![cfg(unix)]

use island_core::bridge::{BridgeEvent, BridgeOptions, WslBridge};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::Duration;

fn fixture_copy(tag: &str) -> PathBuf {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/echo-collector.mjs");
    let dir = std::env::temp_dir().join(format!("island-bridge-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dst = dir.join("collector.mjs");
    std::fs::copy(src, &dst).unwrap();
    dst
}

fn collector_pids(script: &PathBuf) -> Vec<u32> {
    let out = Command::new("ps").args(["-eo", "pid=,args="]).output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains(script.to_str().unwrap()))
        .filter_map(|l| l.split_whitespace().next()?.parse().ok())
        .collect()
}

fn new_bridge(script: &PathBuf) -> (WslBridge, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let bridge = WslBridge::new(
        BridgeOptions {
            collector_script_path: script.to_string_lossy().into_owned(),
            wsl_distro: String::new(),
            poll_interval_sec: 180,
        },
        move |ev| {
            if let BridgeEvent::Snapshot(v) = ev {
                sink.lock().unwrap().push(v);
            }
        },
    );
    (bridge, seen)
}

fn pids_seen_since(seen: &Arc<Mutex<Vec<Value>>>, from: usize) -> Vec<u64> {
    let mut pids: Vec<u64> = seen.lock().unwrap()[from..].iter().filter_map(|v| v["pid"].as_u64()).collect();
    pids.sort();
    pids.dedup();
    pids
}

#[test]
fn restart_keeps_one_collector_and_stop_leaves_none() {
    let script = fixture_copy("restart");
    let (bridge, seen) = new_bridge(&script);
    bridge.start();
    sleep(Duration::from_millis(1200));
    assert_eq!(collector_pids(&script).len(), 1, "before restart");
    assert_eq!(seen.lock().unwrap()[0]["poll"], "180000");

    bridge.restart(None, None);
    sleep(Duration::from_millis(1500));
    let mark = seen.lock().unwrap().len();
    sleep(Duration::from_millis(1000));
    assert_eq!(collector_pids(&script).len(), 1, "after restart");
    assert_eq!(pids_seen_since(&seen, mark).len(), 1, "one PID emitting after restart");

    bridge.refresh_now();
    bridge.set_poll_interval(300);
    sleep(Duration::from_millis(500));
    let all = seen.lock().unwrap().clone();
    assert!(all.iter().any(|v| v["refreshed"] == true), "refresh reached the collector");
    assert!(all.iter().any(|v| v["interval"] == 300), "setInterval reached the collector");

    let res = bridge.install_hooks(false);
    assert!(res.ok);
    assert_eq!(res.message, "hooks ok (uninstall=false)");

    let res = bridge.request(serde_json::json!({ "cmd": "accounts", "op": "pin" }));
    assert_eq!(res["ok"], true);
    assert_eq!(res["message"], "op=pin");
    assert!(res["requestId"].as_u64().is_some());
    assert_eq!(bridge.request(serde_json::json!("x"))["message"], "Comando inválido.");

    bridge.stop();
    sleep(Duration::from_millis(1000));
    assert_eq!(collector_pids(&script).len(), 0, "after stop");
    let res = bridge.install_hooks(false);
    assert_eq!(res.message, "Coletor WSL2 não está conectado no momento.");
    let res = bridge.request(serde_json::json!({ "cmd": "accounts" }));
    assert_eq!(res["message"], "Coletor WSL2 não está conectado no momento.");
}

#[test]
fn unexpected_exit_reconnects_after_delay() {
    let script = fixture_copy("crash");
    let (bridge, seen) = new_bridge(&script);
    bridge.start();
    sleep(Duration::from_millis(1000));
    let first = collector_pids(&script);
    assert_eq!(first.len(), 1);

    // Ask the collector to exit with code 3 (simulates a crash).
    bridge.send_raw_command(&serde_json::json!({ "cmd": "crash" }));
    sleep(Duration::from_millis(800));
    assert_eq!(collector_pids(&script).len(), 0, "crashed");
    assert!(!bridge.is_connected());

    sleep(Duration::from_millis(4500));
    let second = collector_pids(&script);
    assert_eq!(second.len(), 1, "reconnected");
    assert_ne!(first, second);
    let mark = seen.lock().unwrap().len();
    sleep(Duration::from_millis(500));
    assert!(seen.lock().unwrap().len() > mark, "new collector emits snapshots");
    bridge.stop();
    sleep(Duration::from_millis(500));
    assert_eq!(collector_pids(&script).len(), 0);
}

/// Ported from collector/__tests__ R3: >1 MB of stderr must not stall snapshots on stdout.
#[test]
fn drains_large_stderr_without_stalling_snapshots() {
    let dir = std::env::temp_dir().join(format!("island-bridge-noisy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("noisy-collector.mjs");
    std::fs::write(
        &script,
        r#"const chunk = 'E'.repeat(16384) + '\n';
for (let i = 0; i < 70; i++) process.stderr.write(chunk); // > 1.1 MB to stderr
process.stdout.write(JSON.stringify({ type: 'snapshot', data: { ok: true, bytes: 70 * chunk.length } }) + '\n');
setInterval(() => {}, 1000);
process.stdin.on('end', () => process.exit(0));
process.stdin.resume();
"#,
    )
    .unwrap();
    let (bridge, seen) = new_bridge(&script);
    bridge.start();
    let mut got = None;
    for _ in 0..60 {
        if let Some(v) = seen.lock().unwrap().first().cloned() {
            got = Some(v);
            break;
        }
        sleep(Duration::from_millis(50));
    }
    bridge.stop();
    let snap = got.expect("snapshot stalled by stderr backpressure (3s)");
    assert_eq!(snap["ok"], true);
    assert!(snap["bytes"].as_u64().unwrap() > 1_000_000);
    sleep(Duration::from_millis(300));
    assert_eq!(collector_pids(&script).len(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}
