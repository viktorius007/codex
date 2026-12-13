//! Bash must see the normal error for peer lookup on a pipe.

#![cfg(target_os = "linux")]

use codex_protocol::models::PermissionProfile;
use codex_utils_cargo_bin::cargo_bin;
use pretty_assertions::assert_eq;
use std::process::Command;
use std::process::Stdio;

#[test]
fn restricted_network_keeps_bash_from_reading_bashrc_for_pipe_stdin() {
    let temp = tempfile::tempdir().expect("fixture directory");
    std::fs::write(
        temp.path().join(".bashrc"),
        "printf 'startup file read\\n' >&2\n",
    )
    .expect("write startup file");
    let output = Command::new(cargo_bin("codex-linux-sandbox").expect("sandbox binary"))
        .env_clear()
        .env("HOME", temp.path())
        .arg("--sandbox-policy-cwd")
        .arg(temp.path())
        .arg("--permission-profile")
        .arg(serde_json::to_string(&PermissionProfile::read_only()).expect("serialize profile"))
        .args([
            "--apply-seccomp-then-exec",
            "--",
            "/bin/bash",
            "-pc",
            "printf 'command ran\\n'",
        ])
        .stdin(Stdio::piped())
        .output()
        .expect("run Bash under restricted seccomp");
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8(output.stdout).expect("Bash stdout"),
            String::from_utf8(output.stderr).expect("Bash stderr"),
        ),
        (Some(0), "command ran\n".to_string(), String::new()),
    );
}
