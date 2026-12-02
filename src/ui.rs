use std::{
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result};
use crossterm::{
    cursor::MoveTo,
    event::{
        self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind,
    },
    queue,
    style::{Attribute, Print, SetAttribute},
    terminal::{self, Clear, ClearType},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{render, term::TerminalGuard};

const SCROLL_POLL: Duration = Duration::from_millis(100);

/// Run the full-screen reader.
pub fn run_tui(markdown: &str, name: &str, width_cap: u16, images_enabled: bool) -> Result<()> {
    let _guard = TerminalGuard::enter()?;
    let (columns, rows) = terminal::size().context("failed to read the terminal size")?;
    let mut app = App::new(markdown, name, width_cap, images_enabled);
    app.reflow(columns);
    app.run(rows)
}

struct App {
    markdown: String,
    name: String,
    lines: Vec<String>,
    scroll: usize,
    width_cap: u16,
    screen_width: u16,
    images_enabled: bool,
}

impl App {
    fn new(markdown: &str, name: &str, width_cap: u16, images_enabled: bool) -> Self {
        Self {
            markdown: markdown.to_string(),
            name: name.to_string(),
            lines: Vec::new(),
            scroll: 0,
            width_cap,
            screen_width: 80,
            images_enabled,
        }
    }

    fn run(&mut self, mut rows: u16) -> Result<()> {
        let interrupt = Arc::new(AtomicBool::new(false));
        install_signal_handlers(&interrupt);

        let mut dirty = true;
        loop {
            if interrupt.load(Ordering::Relaxed) {
                return Ok(());
            }
            if dirty {
                self.draw(rows)?;
                dirty = false;
            }

            match event::poll(SCROLL_POLL) {
                Ok(true) => match event::read().context("failed to read a terminal event")? {
                    Event::Key(key)
                        if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) =>
                    {
                        if self.handle_key(key, rows) {
                            return Ok(());
                        }
                        dirty = true;
                    }
                    Event::Mouse(mouse) => {
                        if self.handle_mouse(mouse, rows) {
                            dirty = true;
                        }
                    }
                    Event::Resize(columns, new_rows) => {
                        rows = new_rows;
                        self.reflow(columns);
                        dirty = true;
                    }
                    _ => {}
                },
                Ok(false) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error).context("failed to poll terminal events"),
            }
        }
    }

    fn reflow(&mut self, columns: u16) {
        self.screen_width = columns.max(1);
        let available = usize::from(columns.saturating_sub(2)).max(10);
        let width = available.min(usize::from(self.width_cap)).max(10);
        let rendered = render::render_document(
            &self.markdown,
            render::RenderOptions {
                width,
                styled: false,
                images_enabled: self.images_enabled,
            },
        );
        self.lines = rendered.lines().map(ToOwned::to_owned).collect();
        while self.lines.last().is_some_and(|line| line.is_empty()) {
            self.lines.pop();
        }
    }

    fn draw(&self, rows: u16) -> Result<()> {
        let mut stdout = io::stdout();
        let content_height = usize::from(rows.saturating_sub(1));
        let max_scroll = self.max_scroll(content_height);
        let scroll = self.scroll.min(max_scroll);

        queue!(stdout, MoveTo(0, 0), Clear(ClearType::All))?;
        for index in 0..content_height {
            let Some(line) = self.lines.get(scroll + index) else {
                break;
            };
            let text = truncate_to_width(line, usize::from(self.screen_width));
            queue!(stdout, MoveTo(0, index as u16), Print(text))?;
        }

        if rows > 0 {
            let status = self.status(max_scroll, scroll);
            let status = pad_to_width(&status, usize::from(self.screen_width));
            queue!(
                stdout,
                MoveTo(0, rows - 1),
                SetAttribute(Attribute::Reverse),
                Print(status),
                SetAttribute(Attribute::Reset)
            )?;
        }

        stdout.flush().context("failed to flush the terminal")
    }

    fn status(&self, max_scroll: usize, scroll: usize) -> String {
        let percent = scroll
            .saturating_mul(100)
            .checked_div(max_scroll)
            .unwrap_or(100);
        format!(" {}  {}%  q quit  j/k scroll ", self.name, percent.min(100))
    }

    fn max_scroll(&self, content_height: usize) -> usize {
        self.lines.len().saturating_sub(content_height)
    }

    fn handle_key(&mut self, key: KeyEvent, rows: u16) -> bool {
        let content_height = usize::from(rows.saturating_sub(1)).max(1);
        let max_scroll = self.max_scroll(content_height);

        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return true,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return true,
            KeyCode::Char('j') | KeyCode::Down => {
                self.scroll = (self.scroll + 1).min(max_scroll);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.scroll = self.scroll.saturating_sub(1);
            }
            KeyCode::PageDown | KeyCode::Char(' ') => {
                self.scroll = (self.scroll + content_height).min(max_scroll);
            }
            KeyCode::PageUp | KeyCode::Char('b') => {
                self.scroll = self.scroll.saturating_sub(content_height);
            }
            KeyCode::Char('g') | KeyCode::Home => self.scroll = 0,
            KeyCode::Char('G') | KeyCode::End => self.scroll = max_scroll,
            _ => {}
        }

        false
    }

    fn handle_mouse(&mut self, mouse: MouseEvent, rows: u16) -> bool {
        let content_height = usize::from(rows.saturating_sub(1)).max(1);
        let max_scroll = self.max_scroll(content_height);

        match mouse.kind {
            MouseEventKind::ScrollDown => {
                self.scroll = (self.scroll + 1).min(max_scroll);
                true
            }
            MouseEventKind::ScrollUp => {
                self.scroll = self.scroll.saturating_sub(1);
                true
            }
            _ => false,
        }
    }
}

#[cfg(unix)]
fn install_signal_handlers(interrupt: &Arc<AtomicBool>) {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

    for signal in [SIGTERM, SIGHUP, SIGINT] {
        let _ = signal_hook::flag::register(signal, Arc::clone(interrupt));
    }
}

#[cfg(not(unix))]
fn install_signal_handlers(_interrupt: &Arc<AtomicBool>) {}

fn truncate_to_width(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for character in text.chars() {
        let character_width = UnicodeWidthChar::width(character).unwrap_or(0);
        if used + character_width > width {
            break;
        }
        out.push(character);
        used += character_width;
    }
    out
}

fn pad_to_width(text: &str, width: usize) -> String {
    let mut out = truncate_to_width(text, width);
    let used = UnicodeWidthStr::width(out.as_str());
    if used < width {
        out.push_str(&" ".repeat(width - used));
    }
    out
}
