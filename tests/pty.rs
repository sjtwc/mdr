#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    fs,
    io::{Read, Write},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use tempfile::tempdir;

fn run_shell_in_pty(script: &str) -> (String, bool) {
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("open pty");
    let mut command = CommandBuilder::new("sh");
    command.args(["-c", script]);
    let mut child = pair.slave.spawn_command(command).expect("spawn in pty");
    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader().expect("pty reader");
    let mut output = Vec::new();
    reader.read_to_end(&mut output).expect("read pty output");
    let status = child.wait().expect("wait for child");
    (
        String::from_utf8_lossy(&output).to_string(),
        status.success(),
    )
}

#[test]
fn no_args_in_a_tty_prints_help() {
    let binary = env!("CARGO_BIN_EXE_mdr").replace('\'', "'\\''");
    let (output, success) = run_shell_in_pty(&format!("'{binary}'"));
    assert!(success);
    assert!(
        output.contains("Usage:"),
        "help was not printed: {output:?}"
    );
}

#[test]
fn print_in_a_tty_is_styled() {
    let binary = env!("CARGO_BIN_EXE_mdr").replace('\'', "'\\''");
    let (output, success) = run_shell_in_pty(&format!("printf '# Hello\\n' | '{binary}' --print"));
    assert!(success);
    assert!(
        output.contains("\x1b[1m"),
        "styled heading missing: {output:?}"
    );
    assert!(
        !output.contains("\x1b[?1049h"),
        "--print should not open the TUI"
    );
}

#[test]
fn piped_stdin_opens_tui_and_quits_cleanly() {
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("open pty");

    let binary = env!("CARGO_BIN_EXE_mdr").replace('\'', "'\\''");
    let script = format!("printf '# Hello\\n\\nBody text\\n' | '{binary}'");
    let mut command = CommandBuilder::new("sh");
    command.args(["-c", &script]);

    let mut child = pair.slave.spawn_command(command).expect("spawn mdr in pty");
    drop(pair.slave);

    let mut writer = pair.master.take_writer().expect("pty writer");
    let mut reader = pair.master.try_clone_reader().expect("pty reader");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let reader_captured = Arc::clone(&captured);
    let reader_thread = thread::spawn(move || {
        let mut buffer = [0_u8; 4096];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => reader_captured
                    .lock()
                    .expect("capture lock")
                    .extend_from_slice(&buffer[..count]),
            }
        }
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_reader = false;
    while Instant::now() < deadline {
        let text = String::from_utf8_lossy(&captured.lock().expect("capture lock")).to_string();
        if text.contains("\x1b[?1049h") && text.contains("Hello") {
            saw_reader = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    writer.write_all(b"q").expect("send quit");
    writer.flush().expect("flush quit");
    drop(writer);

    let mut exited = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if child.try_wait().expect("wait for mdr").is_some() {
            exited = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if !exited {
        let _ = child.kill();
    }
    let _ = reader_thread.join();

    let text = String::from_utf8_lossy(&captured.lock().expect("capture lock")).to_string();
    assert!(saw_reader, "TUI never rendered: {text:?}");
    assert!(exited, "TUI did not exit after q: {text:?}");
    assert!(
        text.contains("\x1b[?1049h"),
        "missing alternate-screen enter"
    );
    assert!(
        text.contains("\x1b[?1049l"),
        "missing alternate-screen leave"
    );
}

#[test]
fn tui_transmits_and_cleans_up_local_graphics() {
    let dir = tempdir().expect("temp dir");
    let image_path = dir.path().join("pixel.png");
    fs::write(&image_path, include_bytes!("fixtures/pixel.png")).expect("write image");
    let document_path = dir.path().join("graphics.md");
    fs::write(
        &document_path,
        "# Graphics\n\n![Pixel](pixel.png)\n\nAfter the image.\n",
    )
    .expect("write document");

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("open pty");

    let binary = env!("CARGO_BIN_EXE_mdr");
    let mut command = CommandBuilder::new(binary);
    command.arg(&document_path);
    command.env("MDR_GRAPHICS", "1");
    command.env("TERM", "xterm-kitty");
    command.env("TERM_PROGRAM", "kitty");
    command.env_remove("TMUX");
    command.env_remove("STY");

    let mut child = pair.slave.spawn_command(command).expect("spawn mdr");
    drop(pair.slave);

    let mut writer = pair.master.take_writer().expect("pty writer");
    let mut reader = pair.master.try_clone_reader().expect("pty reader");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let reader_captured = Arc::clone(&captured);
    let reader_thread = thread::spawn(move || {
        let mut buffer = [0_u8; 4096];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => reader_captured
                    .lock()
                    .expect("capture lock")
                    .extend_from_slice(&buffer[..count]),
            }
        }
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_graphics = false;
    while Instant::now() < deadline {
        let text = String::from_utf8_lossy(&captured.lock().expect("capture lock")).to_string();
        if text.contains("a=t,f=100,i=1") && text.contains("a=p,i=1") {
            saw_graphics = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    writer.write_all(b"q").expect("send quit");
    writer.flush().expect("flush quit");
    drop(writer);

    let mut exited = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if child.try_wait().expect("wait for mdr").is_some() {
            exited = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if !exited {
        let _ = child.kill();
    }
    let _ = reader_thread.join();

    let text = String::from_utf8_lossy(&captured.lock().expect("capture lock")).to_string();
    assert!(
        saw_graphics,
        "graphics were never transmitted/placed: {text:?}"
    );
    assert!(exited, "TUI did not exit after q");
    assert!(
        text.contains("a=d,d=A"),
        "graphics were not deleted on exit: {text:?}"
    );
}

#[test]
fn nvim_navigation_and_search() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("nav.md");
    fs::write(
        &document_path,
        r#"# Alpha

First paragraph with alpha and beta.

## Beta

Second paragraph with beta.

### Gamma

Third paragraph with [link](https://example.com).

## Delta

Final paragraph.
"#,
    )
    .expect("write document");

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("open pty");

    let binary = env!("CARGO_BIN_EXE_mdr");
    let mut command = CommandBuilder::new(binary);
    command.arg(&document_path);
    command.env("MDR_GRAPHICS", "0");
    command.env("MDR_TEXT_SIZING", "off");
    command.env("TERM", "xterm-256color");
    command.env_remove("TMUX");
    command.env_remove("STY");

    let mut child = pair.slave.spawn_command(command).expect("spawn mdr");
    drop(pair.slave);

    let mut writer = pair.master.take_writer().expect("pty writer");
    let mut reader = pair.master.try_clone_reader().expect("pty reader");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let reader_captured = Arc::clone(&captured);
    let reader_thread = thread::spawn(move || {
        let mut buffer = [0_u8; 4096];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => reader_captured
                    .lock()
                    .expect("capture lock")
                    .extend_from_slice(&buffer[..count]),
            }
        }
    });

    let wait_for = |needle: &str, deadline: Instant| {
        while Instant::now() < deadline {
            let text = String::from_utf8_lossy(&captured.lock().expect("capture lock")).to_string();
            if text.contains(needle) {
                return true;
            }
            thread::sleep(Duration::from_millis(50));
        }
        false
    };

    assert!(wait_for("Alpha", Instant::now() + Duration::from_secs(5)));

    writer.write_all(b"/beta").expect("send search");
    writer.flush().expect("flush search");
    assert!(
        wait_for("/beta [1/3]", Instant::now() + Duration::from_secs(3)),
        "search prompt did not show match count"
    );

    writer.write_all(b"\r").expect("accept search");
    writer.flush().expect("flush accept");
    writer.write_all(b"n").expect("next match");
    writer.flush().expect("flush next");
    assert!(
        wait_for("/beta [2/3]", Instant::now() + Duration::from_secs(3)),
        "n did not advance to the next match"
    );

    writer.write_all(b"N").expect("previous match");
    writer.flush().expect("flush previous");
    assert!(
        wait_for("/beta [1/3]", Instant::now() + Duration::from_secs(3)),
        "N did not return to the previous match"
    );

    writer.write_all(b"gg").expect("go to top");
    writer.flush().expect("flush top");
    thread::sleep(Duration::from_millis(150));

    writer.write_all(b"?beta").expect("backward search");
    writer.flush().expect("flush backward search");
    assert!(
        wait_for("?beta [3/3]", Instant::now() + Duration::from_secs(3)),
        "? did not search backward from the top"
    );
    writer.write_all(b"\r").expect("accept backward search");
    writer.flush().expect("flush backward accept");

    writer.write_all(b"\x1bOP").expect("F1");
    writer.flush().expect("flush F1");
    assert!(
        wait_for("reader help", Instant::now() + Duration::from_secs(3)),
        "F1 did not open help"
    );
    writer.write_all(b"\x1bOP").expect("close F1");
    writer.flush().expect("flush F1 close");
    thread::sleep(Duration::from_millis(200));

    writer.write_all(b"t").expect("open TOC");
    writer.flush().expect("flush TOC");
    assert!(
        wait_for("TOC", Instant::now() + Duration::from_secs(3)),
        "t did not open the TOC"
    );
    writer.write_all(b"\x1b").expect("close TOC");
    writer.flush().expect("flush TOC close");

    writer.write_all(b"\t").expect("cycle link");
    writer.flush().expect("flush link");
    assert!(
        wait_for(
            "https://example.com",
            Instant::now() + Duration::from_secs(3)
        ),
        "Tab did not select the link"
    );

    for keys in [
        b"gg".as_slice(),
        b"G".as_slice(),
        b"\x04".as_slice(),
        b"\x15".as_slice(),
        b"]h".as_slice(),
        b"[h".as_slice(),
        b"zz".as_slice(),
        b"zt".as_slice(),
        b"zb".as_slice(),
    ] {
        writer.write_all(keys).expect("send navigation keys");
        writer.flush().expect("flush navigation keys");
        thread::sleep(Duration::from_millis(100));
    }

    writer.write_all(b"q").expect("quit");
    writer.flush().expect("flush quit");
    drop(writer);

    let mut exited = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if child.try_wait().expect("wait for mdr").is_some() {
            exited = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if !exited {
        let _ = child.kill();
    }
    let _ = reader_thread.join();

    let text = String::from_utf8_lossy(&captured.lock().expect("capture lock")).to_string();
    assert!(exited, "reader did not exit after q");
    assert!(!text.contains("\x1b[2J"), "TUI used a full-screen clear");
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}
