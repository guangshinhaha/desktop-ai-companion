//! The prototype's service starts from the fixed Node with a cleared environment (#219, 0009 item 6).
//! One #[test] only: it changes this process's environment, and no other test may see that.
#![cfg(feature = "prototype")]

use companion_shell::chat::{recovery_service, Service};
use companion_shell::service::StdioService;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

#[test]
fn a_fake_node_or_node_options_in_this_process_is_never_run_and_recovery_has_no_service() {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("companion-env-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let marker = dir.join("fake-node-ran");
    let hook_marker = dir.join("hook-ran");
    let fake = dir.join("node");
    std::fs::write(&fake, format!("#!/bin/sh\n: > '{}'\nexit 0\n", marker.display())).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let hook = dir.join("hook.mjs");
    std::fs::write(&hook, format!("import fs from 'node:fs';\nfs.writeFileSync('{}', '');\n", hook_marker.display())).unwrap();

    let old = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{old}", dir.display()));
    std::env::set_var("NODE_OPTIONS", format!("--import={}", hook.display()));
    std::env::set_var("COMPANION_SERVICE_URL", "http://127.0.0.1:9");

    let svc = StdioService::prototype();
    let mut got = String::new();
    svc.chat(&json!({ "classification": "synthetic", "messages": [{ "role": "user", "content": "hi" }] }), &mut |t| got.push_str(t)).unwrap();
    assert_eq!(got, "This is a mock reply. No model is connected.");
    assert!(!marker.exists(), "a node earlier in PATH was run");
    assert!(!hook_marker.exists(), "NODE_OPTIONS reached the service");
    assert!(recovery_service().is_none(), "the prototype never reads COMPANION_SERVICE_URL for recovery");
}
