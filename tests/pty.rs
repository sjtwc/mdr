#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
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
            cols: 99,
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
        wait_for("read mode help", Instant::now() + Duration::from_secs(3)),
        "F1 did not open help"
    );
    writer.write_all(b"\x1bOP").expect("close F1");
    writer.flush().expect("flush F1 close");
    thread::sleep(Duration::from_millis(200));

    writer.write_all(b"t").expect("open TOC");
    writer.flush().expect("flush TOC");
    assert!(
        wait_for("TOC  j/k select", Instant::now() + Duration::from_secs(3)),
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
        b"H".as_slice(),
        b"M".as_slice(),
        b"L".as_slice(),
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

#[test]
fn j_k_scroll_the_viewport() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("scroll.md");
    let mut document = String::from("# Header\n\n");
    for index in 0..60 {
        document.push_str(&format!("line {index}\n\n"));
    }
    fs::write(&document_path, document).expect("write document");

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

    let last_status = || {
        let text = String::from_utf8_lossy(&captured.lock().expect("capture lock")).to_string();
        let marker = "\x1b[24;1H\x1b[7m";
        let Some(start) = text.rfind(marker) else {
            return String::new();
        };
        let start = start + marker.len();
        let end = text[start..]
            .find('\x1b')
            .map(|offset| start + offset)
            .unwrap_or(text.len());
        text[start..end].to_string()
    };
    let wait_for_status = |needle: &str, deadline: Instant| {
        while Instant::now() < deadline {
            if last_status().contains(needle) {
                return true;
            }
            thread::sleep(Duration::from_millis(50));
        }
        false
    };

    assert!(
        wait_for_status(" 1:", Instant::now() + Duration::from_secs(5)),
        "initial scroll position was not line 1: {:?}",
        last_status()
    );

    writer.write_all(b"j").expect("j");
    writer.flush().expect("flush j");
    assert!(
        wait_for_status(" 2:", Instant::now() + Duration::from_secs(3)),
        "j did not scroll to line 2: {:?}",
        last_status()
    );

    writer.write_all(b"j").expect("j");
    writer.flush().expect("flush j");
    assert!(
        wait_for_status(" 3:", Instant::now() + Duration::from_secs(3)),
        "j did not scroll to line 3: {:?}",
        last_status()
    );

    writer.write_all(b"k").expect("k");
    writer.flush().expect("flush k");
    assert!(
        wait_for_status(" 2:", Instant::now() + Duration::from_secs(3)),
        "k did not scroll back to line 2: {:?}",
        last_status()
    );

    writer.write_all(b"k").expect("k");
    writer.flush().expect("flush k");
    assert!(
        wait_for_status(" 1:", Instant::now() + Duration::from_secs(3)),
        "k did not scroll back to line 1: {:?}",
        last_status()
    );

    writer.write_all(b"k").expect("k at top");
    writer.flush().expect("flush k at top");
    thread::sleep(Duration::from_millis(150));
    assert!(
        last_status().contains(" 1:"),
        "k at the top moved past the first line: {:?}",
        last_status()
    );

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
    assert!(!text.contains('▌'), "focus gutter marker should be hidden");
}
#[test]
fn ghostty_uses_styled_heading_fallback() {
    let binary = env!("CARGO_BIN_EXE_mdr").replace('\'', "'\\''");
    let script = format!("printf '# Header\\n\\nBody\\n' | '{binary}' --tui");
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 20,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("open pty");
    let mut command = CommandBuilder::new("sh");
    command.args(["-c", &script]);
    command.env("TERM", "xterm-ghostty");
    command.env("TERM_PROGRAM", "ghostty");
    command.env("TERM_PROGRAM_VERSION", "1.4.0");
    command.env("MDR_GRAPHICS", "0");
    command.env_remove("MDR_TEXT_SIZING");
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
    let mut saw_heading = false;
    while Instant::now() < deadline {
        let text = String::from_utf8_lossy(&captured.lock().expect("capture lock")).to_string();
        if text.contains("Header") && text.contains("\x1b[?1049h") {
            saw_heading = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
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
    assert!(saw_heading, "header was not rendered: {text:?}");
    assert!(exited, "reader did not exit after q");
    assert!(
        !text.contains("]66;"),
        "Ghostty should not receive automatic OSC 66: {text:?}"
    );
}

#[test]
fn tui_renders_mermaid_diagram() {
    let dir = tempdir().expect("temp dir");
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pixel.png");
    let renderer = dir.path().join("fake-mermaid.sh");
    fs::write(
        &renderer,
        format!(
            "#!/bin/sh\nout=\"\"\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    -o) out=\"$2\"; shift 2 ;;\n    *) shift ;;\n  esac\ndone\ncp '{}' \"$out\"\n",
            fixture.display()
        ),
    )
    .expect("write renderer");
    fs::set_permissions(&renderer, fs::Permissions::from_mode(0o755)).expect("chmod renderer");
    let document_path = dir.path().join("diagram.md");
    fs::write(
        &document_path,
        "# Diagram\n\n```mermaid\ngraph TD; A-->B;\n```\n\nAfter.\n",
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
    command.env("MDR_GRAPHICS", "1");
    command.env("MDR_TEXT_SIZING", "off");
    command.env("MDR_MERMAID_CMD", &renderer);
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

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut saw_graphic = false;
    while Instant::now() < deadline {
        let text = String::from_utf8_lossy(&captured.lock().expect("capture lock")).to_string();
        if text.contains("a=t,f=100") && text.contains("a=p,i=") {
            saw_graphic = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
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
    assert!(saw_graphic, "Mermaid diagram was not placed: {text:?}");
    assert!(exited, "reader did not exit after q");
    assert!(!text.contains("image failed"), "diagram reported failure");
}

/// Minimal PTY driver shared by the hardening tests.
struct Session {
    master: Box<dyn portable_pty::MasterPty + Send>,
    writer: Option<Box<dyn Write + Send>>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    captured: Arc<Mutex<Vec<u8>>>,
    reader: Option<thread::JoinHandle<()>>,
    rows: u16,
}

impl Session {
    fn start(command: CommandBuilder, rows: u16, cols: u16) -> Self {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("open pty");
        let child = pair.slave.spawn_command(command).expect("spawn mdr");
        drop(pair.slave);

        let writer = pair.master.take_writer().expect("pty writer");
        let mut reader = pair.master.try_clone_reader().expect("pty reader");
        let captured = Arc::new(Mutex::new(Vec::new()));
        let capture = Arc::clone(&captured);
        let handle = thread::spawn(move || {
            let mut buffer = [0_u8; 4096];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => capture
                        .lock()
                        .expect("capture lock")
                        .extend_from_slice(&buffer[..count]),
                }
            }
        });

        Self {
            master: pair.master,
            writer: Some(writer),
            child,
            captured,
            reader: Some(handle),
            rows,
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.captured.lock().expect("capture lock")).to_string()
    }

    fn len(&self) -> usize {
        self.captured.lock().expect("capture lock").len()
    }

    fn wait_for(&self, needle: &str, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.text().contains(needle) {
                return true;
            }
            thread::sleep(Duration::from_millis(50));
        }
        false
    }

    fn last_status(&self) -> String {
        let text = self.text();
        let marker = format!("\x1b[{};1H\x1b[7m", self.rows);
        let Some(start) = text.rfind(&marker) else {
            return String::new();
        };
        let start = start + marker.len();
        let end = text[start..]
            .find('\x1b')
            .map(|offset| start + offset)
            .unwrap_or(text.len());
        text[start..end].to_string()
    }

    fn wait_for_status(&self, needle: &str, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.last_status().contains(needle) {
                return true;
            }
            thread::sleep(Duration::from_millis(50));
        }
        false
    }

    fn send(&mut self, bytes: &[u8]) {
        let writer = self.writer.as_mut().expect("pty writer");
        writer.write_all(bytes).expect("write to pty");
        writer.flush().expect("flush pty");
    }

    fn resize(&self, rows: u16, cols: u16) {
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("resize pty");
    }

    fn signal(&self, signal: &str) {
        let pid = self.child.process_id().expect("child pid");
        let status = std::process::Command::new("kill")
            .arg(format!("-{signal}"))
            .arg(pid.to_string())
            .status()
            .expect("run kill");
        assert!(status.success(), "kill -{signal} failed");
    }

    fn wait_for_exit(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.child.try_wait().expect("wait for mdr").is_some() {
                return true;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        false
    }

    fn join(&mut self) {
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
    }

    fn finish(mut self) -> String {
        drop(self.writer.take());
        let exited = self.wait_for_exit(Duration::from_secs(5));
        self.join();
        let text = self.text();
        assert!(exited, "reader did not exit: {text:?}");
        text
    }

    fn quit(mut self) -> String {
        self.send(b"q");
        self.finish()
    }
}

fn kitty_command(path: &std::path::Path) -> CommandBuilder {
    let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_mdr"));
    command.arg(path);
    command.env("MDR_GRAPHICS", "1");
    command.env("MDR_TEXT_SIZING", "off");
    command.env("TERM", "xterm-kitty");
    command.env("TERM_PROGRAM", "kitty");
    command.env_remove("TMUX");
    command.env_remove("STY");
    command
}

#[test]
fn resize_preserves_the_visible_anchor() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("resize.md");
    let mut document = String::from("# Header\n\n");
    for index in 0..60 {
        document.push_str(&format!("line {index:03} content\n\n"));
    }
    fs::write(&document_path, document).expect("write document");

    let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_mdr"));
    command.arg(&document_path);
    command.env("MDR_GRAPHICS", "0");
    command.env("MDR_TEXT_SIZING", "off");
    command.env("TERM", "xterm-256color");
    command.env_remove("TMUX");
    command.env_remove("STY");

    let mut session = Session::start(command, 24, 80);
    assert!(
        session.wait_for("line 000", Duration::from_secs(5)),
        "initial frame did not render"
    );

    // Twenty one-line scrolls put `line 009` at the top of the viewport.
    session.send(b"jjjjjjjjjjjjjjjjjjjj");
    assert!(
        session.wait_for(" 21:", Duration::from_secs(5)),
        "scroll position did not reach line 21: {:?}",
        session.text()
    );

    let before = session.len();
    session.resize(20, 60);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut redrawn = false;
    while Instant::now() < deadline {
        let text = session.text();
        if text[before.min(text.len())..].contains("line 009")
            && text[before.min(text.len())..].contains(" 21:")
        {
            redrawn = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(
        redrawn,
        "resize did not keep the anchored line: {:?}",
        session.text()
    );

    let text = session.quit();
    assert!(
        text.contains("\x1b[?1049l"),
        "resize session did not restore the terminal"
    );
}

#[test]
fn signals_restore_the_terminal() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("signal.md");
    fs::write(&document_path, "# Signal\n\nBody text\n").expect("write document");

    for signal in ["TERM", "INT"] {
        let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_mdr"));
        command.arg(&document_path);
        command.env("MDR_GRAPHICS", "0");
        command.env("MDR_TEXT_SIZING", "off");
        command.env("TERM", "xterm-256color");
        command.env_remove("TMUX");
        command.env_remove("STY");

        let session = Session::start(command, 24, 80);
        assert!(
            session.wait_for("\x1b[?1049h", Duration::from_secs(5)),
            "reader never entered the alternate screen"
        );
        assert!(
            session.wait_for("Body text", Duration::from_secs(5)),
            "reader never drew the document"
        );

        session.signal(signal);
        let text = session.finish();
        assert!(
            text.contains("\x1b[?1049l"),
            "SIG{signal} did not leave the alternate screen: {text:?}"
        );
        assert!(
            text.contains("\x1b[?25h"),
            "SIG{signal} did not restore the cursor: {text:?}"
        );
        assert!(
            !text.to_lowercase().contains("panicked"),
            "SIG{signal} panicked: {text:?}"
        );
    }
}

#[test]
fn scrolling_does_not_retransmit_images() {
    let dir = tempdir().expect("temp dir");
    fs::write(
        dir.path().join("pixel.png"),
        include_bytes!("fixtures/pixel.png"),
    )
    .expect("write image");
    let document_path = dir.path().join("scroll-image.md");
    let mut document = String::from("# Graphics\n\n![Pixel](pixel.png)\n\n");
    for index in 0..80 {
        document.push_str(&format!("after {index}\n\n"));
    }
    fs::write(&document_path, document).expect("write document");

    let mut session = Session::start(kitty_command(&document_path), 24, 80);
    assert!(
        session.wait_for("a=t,f=100", Duration::from_secs(5)),
        "image was never transmitted: {:?}",
        session.text()
    );

    let transmissions = session.text().matches("a=t,f=100").count();
    assert_eq!(transmissions, 1);

    for _ in 0..3 {
        session.send(b"G");
        thread::sleep(Duration::from_millis(150));
        session.send(b"gg");
        thread::sleep(Duration::from_millis(150));
    }

    let transmissions = session.text().matches("a=t,f=100").count();
    assert_eq!(
        transmissions, 1,
        "scrolling retransmitted the image {} times",
        transmissions
    );

    let text = session.quit();
    assert!(
        text.contains("a=d,d=A"),
        "image placement was not deleted on exit: {text:?}"
    );
}

fn plain_command(path: &std::path::Path) -> CommandBuilder {
    let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_mdr"));
    command.arg(path);
    command.env("MDR_GRAPHICS", "0");
    command.env("MDR_TEXT_SIZING", "off");
    command.env("TERM", "xterm-256color");
    command.env_remove("TMUX");
    command.env_remove("STY");
    command
}

#[test]
fn editing_the_file_reloads_in_place() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("live.md");
    fs::write(&document_path, "# Live\n\nOriginal body\n").expect("write document");

    let session = Session::start(plain_command(&document_path), 24, 80);
    assert!(
        session.wait_for("Original body", Duration::from_secs(5)),
        "initial document did not render: {:?}",
        session.text()
    );

    fs::write(&document_path, "# Live\n\nReloaded body\n").expect("rewrite document");
    assert!(
        session.wait_for("Reloaded body", Duration::from_secs(5)),
        "watch did not reload the document: {:?}",
        session.text()
    );
    assert!(
        session.wait_for("reloaded", Duration::from_secs(2)),
        "reload status was not shown"
    );

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn reload_preserves_the_visible_anchor() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("anchor.md");
    let mut document = String::from("# Header\n\n");
    for index in 0..60 {
        document.push_str(&format!("line {index:03} content\n\n"));
    }
    fs::write(&document_path, &document).expect("write document");

    let mut session = Session::start(plain_command(&document_path), 24, 80);
    assert!(
        session.wait_for("line 000", Duration::from_secs(5)),
        "initial frame did not render"
    );

    session.send(b"jjjjjjjjjjjjjjjjjjjj");
    assert!(
        session.wait_for(" 21:", Duration::from_secs(5)),
        "scroll position did not reach line 21: {:?}",
        session.text()
    );

    // Insert a paragraph before the viewport, shifting the anchored line down.
    fs::write(
        &document_path,
        document.replacen("# Header\n\n", "# Header\n\nnew intro\n\n", 1),
    )
    .expect("rewrite document");

    assert!(
        session.wait_for(" 23:", Duration::from_secs(5)),
        "reload did not keep the anchored line: {:?}",
        session.text()
    );

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn no_watch_keeps_the_document_until_forced_reload() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("static.md");
    fs::write(&document_path, "# Static\n\nOriginal body\n").expect("write document");

    let mut command = plain_command(&document_path);
    command.arg("--no-watch");
    let mut session = Session::start(command, 24, 80);
    assert!(
        session.wait_for("Original body", Duration::from_secs(5)),
        "initial document did not render"
    );

    fs::write(&document_path, "# Static\n\nForced body\n").expect("rewrite document");
    thread::sleep(Duration::from_millis(1200));
    assert!(
        !session.text().contains("Forced body"),
        "--no-watch reloaded automatically: {:?}",
        session.text()
    );

    session.send(b"r");
    assert!(
        session.wait_for("Forced body", Duration::from_secs(5)),
        "r did not force a reload: {:?}",
        session.text()
    );

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn deleting_the_file_keeps_the_previous_document() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("deleted.md");
    fs::write(&document_path, "# Deleted\n\nOriginal body\n").expect("write document");

    let session = Session::start(plain_command(&document_path), 24, 80);
    assert!(
        session.wait_for("Original body", Duration::from_secs(5)),
        "initial document did not render"
    );

    fs::remove_file(&document_path).expect("remove document");
    assert!(
        session.wait_for("reload failed", Duration::from_secs(5)),
        "deleting the file did not report an error: {:?}",
        session.text()
    );

    fs::write(&document_path, "# Deleted\n\nRecovered body\n").expect("recreate document");
    assert!(
        session.wait_for("Recovered body", Duration::from_secs(5)),
        "recreated file did not reload: {:?}",
        session.text()
    );

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn stdin_reload_reports_nothing_to_reload() {
    let binary = env!("CARGO_BIN_EXE_mdr").replace('\'', "'\\''");
    let script = format!("printf '# Stdin\\n\\nBody text\\n' | '{binary}'");
    let mut command = CommandBuilder::new("sh");
    command.args(["-c", &script]);
    command.env("MDR_GRAPHICS", "0");
    command.env("MDR_TEXT_SIZING", "off");
    command.env("TERM", "xterm-256color");
    command.env_remove("TMUX");
    command.env_remove("STY");

    let mut session = Session::start(command, 24, 80);
    assert!(
        session.wait_for("Body text", Duration::from_secs(5)),
        "stdin document did not render"
    );

    session.send(b"r");
    assert!(
        session.wait_for("nothing to reload for stdin", Duration::from_secs(3)),
        "stdin reload did not report a status message: {:?}",
        session.text()
    );

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn image_only_changes_refresh_the_graphic() {
    let dir = tempdir().expect("temp dir");
    let image_path = dir.path().join("pixel.png");
    fs::write(&image_path, include_bytes!("fixtures/pixel.png")).expect("write image");
    let document_path = dir.path().join("image.md");
    fs::write(
        &document_path,
        "# Image\n\n![Pixel](pixel.png)\n\nAfter the image.\n",
    )
    .expect("write document");

    let session = Session::start(kitty_command(&document_path), 24, 80);
    assert!(
        session.wait_for("a=t,f=100", Duration::from_secs(5)),
        "image was never transmitted: {:?}",
        session.text()
    );

    // Swap the pixel for the SVG fixture; the loader detects SVG content even
    // though the path still ends in .png.
    fs::write(&image_path, include_bytes!("fixtures/icon.svg")).expect("replace image");

    let deadline = Instant::now() + Duration::from_secs(6);
    let mut retransmitted = false;
    while Instant::now() < deadline {
        if session.text().matches("a=t,f=100").count() >= 2 {
            retransmitted = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(
        retransmitted,
        "image-only change did not retransmit the graphic: {:?}",
        session.text()
    );

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn sidebar_navigates_headings() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("outline.md");
    let mut document = String::from("# Alpha\n\n");
    for index in 0..40 {
        document.push_str(&format!("filler {index}\n\n"));
    }
    document.push_str("## Beta\n\n");
    for index in 0..40 {
        document.push_str(&format!("beta filler {index}\n\n"));
    }
    document.push_str("## Gamma\n\n");
    for index in 0..40 {
        document.push_str(&format!("gamma filler {index}\n\n"));
    }
    fs::write(&document_path, document).expect("write document");

    let mut session = Session::start(plain_command(&document_path), 30, 120);
    assert!(
        session.wait_for("Contents", Duration::from_secs(5)),
        "sidebar did not render: {:?}",
        session.text()
    );
    assert!(
        session.wait_for_status(" 1:", Duration::from_secs(5)),
        "initial status was not line 1: {:?}",
        session.last_status()
    );

    session.send(b"\x0c");
    assert!(
        session.wait_for_status("j/k move", Duration::from_secs(3)),
        "Ctrl-L did not focus the sidebar: {:?}",
        session.last_status()
    );

    session.send(b"j");
    session.send(b"\r");
    assert!(
        session.wait_for_status(" 83:", Duration::from_secs(5)),
        "Enter did not jump to Beta: {:?}",
        session.last_status()
    );
    assert!(
        !session.last_status().contains("j/k move"),
        "focus did not return to the document: {:?}",
        session.last_status()
    );

    session.send(b"\x0c");
    assert!(
        session.wait_for_status("j/k move", Duration::from_secs(3)),
        "Ctrl-L did not refocus the sidebar"
    );
    session.send(b"\x08");
    thread::sleep(Duration::from_millis(300));
    assert!(
        !session.last_status().contains("j/k move"),
        "Ctrl-H did not return to the document: {:?}",
        session.last_status()
    );

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn narrow_terminals_hide_the_sidebar_and_keep_the_toc() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("narrow.md");
    fs::write(
        &document_path,
        "# Alpha\n\nBody text.\n\n## Beta\n\nMore text.\n",
    )
    .expect("write document");

    let mut session = Session::start(plain_command(&document_path), 24, 80);
    assert!(
        session.wait_for("Alpha", Duration::from_secs(5)),
        "document did not render"
    );
    assert!(
        !session.text().contains("Contents"),
        "sidebar should be hidden on a narrow terminal"
    );

    session.send(b"t");
    assert!(
        session.wait_for("TOC", Duration::from_secs(3)),
        "t did not open the modal TOC on a narrow terminal: {:?}",
        session.text()
    );

    session.send(b"\x1b");
    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn resizing_toggles_the_sidebar() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("resize-sidebar.md");
    let mut document = String::from("# Alpha\n\n");
    for index in 0..40 {
        document.push_str(&format!("line {index}\n\n"));
    }
    document.push_str("## Beta\n\nEnd.\n");
    fs::write(&document_path, document).expect("write document");

    let session = Session::start(plain_command(&document_path), 24, 120);
    assert!(
        session.wait_for("Contents", Duration::from_secs(5)),
        "sidebar did not render on a wide terminal"
    );

    let before = session.len();
    session.resize(24, 80);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let text = session.text();
        if text[before.min(text.len())..].contains("Alpha") {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let text = session.text();
    assert!(
        !text[before.min(text.len())..].contains("Contents"),
        "sidebar was not hidden after shrinking: {:?}",
        &text[before.min(text.len())..]
    );

    let before = session.len();
    session.resize(24, 120);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut restored = false;
    while Instant::now() < deadline {
        let text = session.text();
        if text[before.min(text.len())..].contains("Contents") {
            restored = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(restored, "sidebar did not return after widening");

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn wide_terminals_toggle_the_sidebar_with_t() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("toggle-sidebar.md");
    fs::write(
        &document_path,
        "# Alpha\n\nBody.\n\n## Beta\n\nMore body.\n",
    )
    .expect("write document");

    let mut session = Session::start(plain_command(&document_path), 24, 120);
    assert!(
        session.wait_for("Contents", Duration::from_secs(5)),
        "sidebar did not render on a wide terminal"
    );

    let before = session.len();
    session.send(b"t");
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let text = session.text();
        if text[before.min(text.len())..].contains("Alpha") {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let text = session.text();
    assert!(
        !text[before.min(text.len())..].contains("Contents"),
        "t did not hide the sidebar: {:?}",
        &text[before.min(text.len())..]
    );

    session.send(b"t");
    assert!(
        session.wait_for_status("j/k move", Duration::from_secs(3)),
        "t did not show and focus the sidebar: {:?}",
        session.last_status()
    );

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn source_mode_toggles_and_hides_the_sidebar() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("source.md");
    fs::write(
        &document_path,
        "# Alpha\n\n**bold** text\n\n```rust\nfn main() {}\n```\n",
    )
    .expect("write document");

    let mut session = Session::start(plain_command(&document_path), 24, 120);
    assert!(
        session.wait_for("Contents", Duration::from_secs(5)),
        "sidebar did not render"
    );

    let before = session.len();
    session.send(b"s");
    assert!(
        session.wait_for("# Alpha", Duration::from_secs(5)),
        "source mode did not show raw Markdown: {:?}",
        session.text()
    );
    assert!(
        session.wait_for_status("s rendered", Duration::from_secs(3)),
        "source status was not shown: {:?}",
        session.last_status()
    );
    let text = session.text();
    assert!(
        !text[before.min(text.len())..].contains("Contents"),
        "sidebar should be hidden in source mode: {:?}",
        &text[before.min(text.len())..]
    );

    session.send(b"s");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut rendered = false;
    while Instant::now() < deadline {
        if !session.last_status().contains("s rendered") {
            rendered = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(rendered, "s did not return to rendered mode");

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn source_mode_keeps_separate_scroll_and_searches_raw_text() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("source-scroll.md");
    let mut document = String::from("# Alpha\n\n");
    for index in 0..60 {
        document.push_str(&format!("line {index:03}\n\n"));
    }
    fs::write(&document_path, document).expect("write document");

    let mut session = Session::start(plain_command(&document_path), 24, 120);
    assert!(
        session.wait_for_status(" 1:", Duration::from_secs(5)),
        "initial rendered position was not line 1"
    );

    session.send(b"jjjjjjjjjjjjjjjjjjjj");
    assert!(
        session.wait_for_status(" 21:", Duration::from_secs(5)),
        "rendered scroll did not reach line 21: {:?}",
        session.last_status()
    );

    session.send(b"s");
    assert!(
        session.wait_for_status(" 1:", Duration::from_secs(5)),
        "source view did not start at its own line 1: {:?}",
        session.last_status()
    );

    session.send(b"jjjjjjjjjj");
    assert!(
        session.wait_for_status(" 11:", Duration::from_secs(5)),
        "source scroll did not reach line 11: {:?}",
        session.last_status()
    );

    session.send(b"s");
    assert!(
        session.wait_for_status(" 21:", Duration::from_secs(5)),
        "rendered scroll position was not restored: {:?}",
        session.last_status()
    );

    session.send(b"s");
    assert!(
        session.wait_for_status(" 11:", Duration::from_secs(5)),
        "source scroll position was not restored: {:?}",
        session.last_status()
    );

    session.send(b"/");
    session.send(b"#");
    assert!(
        session.wait_for_status("/# [1/1]", Duration::from_secs(3)),
        "search did not run over raw source lines: {:?}",
        session.last_status()
    );
    session.send(b"\x1b");
    thread::sleep(Duration::from_millis(250));

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn source_mode_reloads_raw_text() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("source-reload.md");
    fs::write(&document_path, "# Alpha\n\nOld body\n").expect("write document");

    let mut session = Session::start(plain_command(&document_path), 24, 80);
    assert!(
        session.wait_for("Alpha", Duration::from_secs(5)),
        "initial document did not render"
    );

    session.send(b"s");
    assert!(
        session.wait_for("# Alpha", Duration::from_secs(5)),
        "source mode did not render"
    );

    fs::write(&document_path, "# Alpha\n\nNew body\n").expect("rewrite document");
    assert!(
        session.wait_for("New body", Duration::from_secs(5)),
        "source mode did not reload: {:?}",
        session.text()
    );
    assert!(
        session.wait_for_status("s rendered", Duration::from_secs(3)),
        "source status was lost after reload: {:?}",
        session.last_status()
    );

    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn select_mode_releases_and_restores_the_mouse() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("select.md");
    fs::write(&document_path, "# Alpha\n\nBody text.\n").expect("write document");

    let mut session = Session::start(plain_command(&document_path), 24, 80);
    assert!(
        session.wait_for("Alpha", Duration::from_secs(5)),
        "document did not render"
    );

    let before = session.len();
    session.send(b"v");
    assert!(
        session.wait_for_status("drag to copy", Duration::from_secs(3)),
        "select mode did not show its hint: {:?}",
        session.last_status()
    );
    let text = session.text();
    assert!(
        text[before.min(text.len())..].contains("\x1b[?1000l"),
        "select mode did not release mouse capture"
    );

    let before = session.len();
    session.send(b"\x1b");
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut restored = false;
    while Instant::now() < deadline {
        if !session.last_status().contains("drag to copy") {
            restored = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(restored, "Esc did not leave select mode");
    let text = session.text();
    assert!(
        text[before.min(text.len())..].contains("\x1b[?1000h"),
        "select mode did not re-enable mouse capture"
    );

    thread::sleep(Duration::from_millis(250));
    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}

#[test]
fn configured_sidebar_modes_are_respected() {
    let dir = tempdir().expect("temp dir");
    let document_path = dir.path().join("config-sidebar.md");
    fs::write(
        &document_path,
        "# Alpha\n\nBody.\n\n## Beta\n\nMore body.\n",
    )
    .expect("write document");

    let off_config = dir.path().join("off.toml");
    fs::write(&off_config, "[ui]\nsidebar = \"off\"\n").expect("write off config");
    let mut command = plain_command(&document_path);
    command.arg("--config");
    command.arg(&off_config);
    let mut session = Session::start(command, 24, 120);
    assert!(
        session.wait_for("Alpha", Duration::from_secs(5)),
        "document did not render"
    );
    assert!(
        !session.text().contains("Contents"),
        "sidebar = off still rendered the sidebar"
    );
    session.send(b"t");
    assert!(
        session.wait_for("TOC  j/k select", Duration::from_secs(3)),
        "t did not fall back to the modal TOC when the sidebar is off: {:?}",
        session.text()
    );
    session.send(b"\x1b");
    thread::sleep(Duration::from_millis(250));
    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");

    let on_config = dir.path().join("on.toml");
    fs::write(&on_config, "[ui]\nsidebar = \"on\"\n").expect("write on config");
    let mut command = plain_command(&document_path);
    command.arg("--config");
    command.arg(&on_config);
    let session = Session::start(command, 24, 80);
    assert!(
        session.wait_for("Contents", Duration::from_secs(5)),
        "sidebar = on did not render at 80 columns: {:?}",
        session.text()
    );
    let text = session.quit();
    assert!(!text.to_lowercase().contains("panicked"), "reader panicked");
}
