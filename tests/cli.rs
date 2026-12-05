#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};

use tempfile::{NamedTempFile, tempdir};

fn document() -> NamedTempFile {
    let mut file = NamedTempFile::new().expect("temp file");
    writeln!(
        file,
        "# Hello\n\n**bold** and [link](https://example.com)\n\n```rust\nfn main() {{}}\n```"
    )
    .expect("write temp file");
    file
}

#[test]
fn print_to_pipe_is_plain_text() {
    let file = document();
    let output = Command::new(env!("CARGO_BIN_EXE_mdr"))
        .arg("--print")
        .arg(file.path())
        .stdin(Stdio::null())
        .output()
        .expect("run mdr");

    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("# Hello"));
    assert!(text.contains("https://example.com"));
    assert!(
        !text.contains('\x1b'),
        "piped output leaked escapes: {text:?}"
    );
}

#[test]
fn file_to_pipe_defaults_to_plain_text() {
    let file = document();
    let output = Command::new(env!("CARGO_BIN_EXE_mdr"))
        .arg(file.path())
        .stdin(Stdio::null())
        .output()
        .expect("run mdr");

    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("# Hello"));
    assert!(
        !text.contains('\x1b'),
        "piped output leaked escapes: {text:?}"
    );
}

#[test]
fn force_ansi_emits_escapes_on_a_pipe() {
    let file = document();
    let output = Command::new(env!("CARGO_BIN_EXE_mdr"))
        .arg("--print")
        .arg("--force-ansi")
        .arg(file.path())
        .stdin(Stdio::null())
        .output()
        .expect("run mdr");

    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains('\x1b'), "force-ansi should emit escapes");
    assert!(text.contains("\x1b]8;;https://example.com"));
}

#[test]
fn no_color_wins_over_force_ansi() {
    let file = document();
    let output = Command::new(env!("CARGO_BIN_EXE_mdr"))
        .arg("--print")
        .arg("--force-ansi")
        .arg("--no-color")
        .arg(file.path())
        .stdin(Stdio::null())
        .output()
        .expect("run mdr");

    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(!text.contains('\x1b'), "no-color should suppress escapes");
}

#[test]
fn tui_requires_a_terminal() {
    let file = document();
    let output = Command::new(env!("CARGO_BIN_EXE_mdr"))
        .arg("--tui")
        .arg(file.path())
        .stdin(Stdio::null())
        .output()
        .expect("run mdr");

    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("--tui requires stdout to be a terminal"),
        "unexpected error: {error:?}"
    );
}

#[test]
fn missing_file_reports_an_error() {
    let dir = tempdir().expect("temp dir");
    let missing = dir.path().join("missing.md");
    let output = Command::new(env!("CARGO_BIN_EXE_mdr"))
        .arg(&missing)
        .stdin(Stdio::null())
        .output()
        .expect("run mdr");

    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("failed to read"),
        "unexpected error: {error:?}"
    );
}

#[test]
fn a_directory_is_rejected() {
    let dir = tempdir().expect("temp dir");
    let output = Command::new(env!("CARGO_BIN_EXE_mdr"))
        .arg(dir.path())
        .stdin(Stdio::null())
        .output()
        .expect("run mdr");

    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("failed to read"),
        "unexpected error: {error:?}"
    );
}

#[test]
fn invalid_config_warns_and_continues() {
    let file = document();
    let mut config = NamedTempFile::new().expect("config file");
    writeln!(config, "this is not valid toml = [").expect("write config");

    let output = Command::new(env!("CARGO_BIN_EXE_mdr"))
        .arg("--config")
        .arg(config.path())
        .arg("--print")
        .arg(file.path())
        .stdin(Stdio::null())
        .output()
        .expect("run mdr");

    assert!(output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("using defaults"),
        "missing config warning: {error:?}"
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("# Hello"));
}

#[test]
fn broken_pipe_does_not_fail() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("large.md");
    let mut document = String::new();
    for index in 0..20_000 {
        document.push_str(&format!(
            "# Heading {index}\n\nParagraph {index} with some text.\n\n"
        ));
    }
    fs::write(&document_path, document).expect("write document");

    let mut child = Command::new(env!("CARGO_BIN_EXE_mdr"))
        .arg("--print")
        .arg(&document_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn mdr");

    // Closing the read end makes the next write fail with EPIPE.
    drop(child.stdout.take());
    let status = child.wait().expect("wait for mdr");
    assert!(status.success(), "broken pipe should not fail: {status}");
}

#[test]
fn empty_document_prints_nothing() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("empty.md");
    fs::write(&document_path, "").expect("write document");

    let output = Command::new(env!("CARGO_BIN_EXE_mdr"))
        .arg("--print")
        .arg(&document_path)
        .stdin(Stdio::null())
        .output()
        .expect("run mdr");

    assert!(output.status.success());
    assert!(output.stdout.is_empty());
}
