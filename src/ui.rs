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

use crate::{
    doc::Document,
    layout::{self, LayoutOptions, Line},
    render::paint,
    term::TerminalGuard,
    theme::Theme,
};

const SCROLL_POLL: Duration = Duration::from_millis(100);

/// Run the full-screen reader.
pub fn run_tui(
    document: &Document,
    name: &str,
    width_cap: u16,
    images_enabled: bool,
    theme: &Theme,
    text_sizing: bool,
) -> Result<()> {
    let _guard = TerminalGuard::enter()?;
    let (columns, rows) = terminal::size().context("failed to read the terminal size")?;
    let mut app = App::new(
        document,
        name,
        width_cap,
        images_enabled,
        theme,
        text_sizing,
    );
    app.reflow(columns);
    app.run(rows)
}

struct App<'a> {
    document: &'a Document,
    theme: &'a Theme,
    name: String,
    lines: Vec<Line>,
    scroll: usize,
    width_cap: u16,
    article_width: usize,
    screen_width: u16,
    images_enabled: bool,
    text_sizing: bool,
}

impl<'a> App<'a> {
    fn new(
        document: &'a Document,
        name: &str,
        width_cap: u16,
        images_enabled: bool,
        theme: &'a Theme,
        text_sizing: bool,
    ) -> Self {
        Self {
            document,
            theme,
            name: name.to_string(),
            lines: Vec::new(),
            scroll: 0,
            width_cap,
            article_width: usize::from(width_cap),
            screen_width: 80,
            images_enabled,
            text_sizing,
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
        self.article_width = width;
        let rendered = layout::layout(
            self.document,
            &LayoutOptions {
                width,
                text_sizing: self.text_sizing,
                images_enabled: self.images_enabled,
                styled: true,
                theme: self.theme,
            },
        );
        self.lines = rendered.lines;
    }

    fn draw(&self, rows: u16) -> Result<()> {
        let mut stdout = io::stdout();
        let content_height = usize::from(rows.saturating_sub(1));
        let max_scroll = self.max_scroll(content_height);
        let scroll = self.scroll.min(max_scroll);

        queue!(stdout, MoveTo(0, 0), Clear(ClearType::All))?;
        let left = usize::from(self.screen_width).saturating_sub(self.article_width) / 2;
        let mut screen_row = 0;
        let mut line_index = scroll;
        while screen_row < content_height && line_index < self.lines.len() {
            let line = &self.lines[line_index];
            let text = paint::paint_line(line, self.theme, true, self.text_sizing, false);
            queue!(stdout, MoveTo(left as u16, screen_row as u16), Print(text))?;
            let advance = if self.text_sizing && line.scale > 1 {
                usize::from(line.scale)
            } else {
                1
            };
            screen_row += advance;
            line_index += advance;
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

fn pad_to_width(text: &str, width: usize) -> String {
    let mut out = truncate_to_width(text, width);
    let used = UnicodeWidthStr::width(out.as_str());
    if used < width {
        out.push_str(&" ".repeat(width - used));
    }
    out
}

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
