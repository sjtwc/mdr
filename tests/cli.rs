#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    io::Write,
    process::{Command, Stdio},
};

use tempfile::NamedTempFile;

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
