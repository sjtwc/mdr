use std::{
    collections::{HashMap, HashSet},
    io::{self, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use crossterm::{
    cursor::MoveTo,
    event::{
        self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    },
    queue,
    style::{Attribute, Color, Print, SetAttribute, SetBackgroundColor, SetForegroundColor},
    terminal::{self, Clear, ClearType},
};
use regex::{Regex, RegexBuilder};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    doc::Document,
    image::{CELL_HEIGHT, CELL_WIDTH, ImageAsset, ImageMap, PreparedImages, RemoteResult},
    kitty::{self, Registry, SourceRect},
    layout::{self, GraphicCell, LayoutOptions, Line, LineKind, Span, TextStyle},
    render::paint,
    term::TerminalGuard,
    theme::Theme,
};

const SCROLL_POLL: Duration = Duration::from_millis(100);
const PENDING_TIMEOUT: Duration = Duration::from_millis(700);
const HALF_PAGE_MIN: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Forward,
    Backward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Match {
    line: usize,
    start: usize,
    end: usize,
}

#[derive(Debug, Default)]
struct Search {
    active: bool,
    query: String,
    direction: Option<Direction>,
    matcher: Option<Regex>,
    matches: Vec<Match>,
    current: Option<usize>,
    highlight: bool,
    saved_focus: usize,
    saved_scroll: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    G,
    Z,
    NextBracket,
    PrevBracket,
}

#[derive(Debug, Clone)]
struct TocEntry {
    level: u8,
    title: String,
    line: usize,
}

#[derive(Debug, Default)]
struct Toc {
    open: bool,
    index: usize,
    entries: Vec<TocEntry>,
}

#[derive(Debug, Clone)]
struct LinkRef {
    line: usize,
    start: usize,
    end: usize,
    url: String,
}

#[derive(Debug, Clone, Copy)]
struct Highlight {
    start: usize,
    end: usize,
    style: TextStyle,
}

/// Run the full-screen reader.
#[allow(clippy::too_many_arguments)]
pub fn run_tui(
    document: &Document,
    prepared: PreparedImages,
    name: &str,
    width_cap: u16,
    images_enabled: bool,
    graphics: bool,
    max_image_rows: usize,
    theme: &Theme,
    text_sizing: bool,
) -> Result<()> {
    let _guard = TerminalGuard::enter()?;
    let (columns, rows) = terminal::size().context("failed to read the terminal size")?;
    let (cell_width, cell_height) = cell_metrics();
    let mut app = App::new(
        document,
        prepared,
        name,
        width_cap,
        images_enabled,
        graphics,
        max_image_rows,
        cell_width,
        cell_height,
        theme,
        text_sizing,
    );
    app.reflow(columns, rows);
    app.run(rows)
}

struct App<'a> {
    document: &'a Document,
    images: ImageMap,
    image_by_id: HashMap<u32, Arc<ImageAsset>>,
    pending: HashSet<String>,
    remote_rx: Option<Receiver<RemoteResult>>,
    failed_images: usize,
    theme: &'a Theme,
    name: String,
    lines: Vec<Line>,
    scroll: usize,
    focus: usize,
    key_pending: Option<Pending>,
    pending_since: Instant,
    search: Search,
    toc: Toc,
    links: Vec<LinkRef>,
    selected_link: Option<usize>,
    jump_back: Vec<usize>,
    jump_forward: Vec<usize>,
    status_message: Option<String>,
    width_cap: u16,
    article_width: usize,
    screen_width: u16,
    images_enabled: bool,
    graphics: bool,
    max_image_rows: usize,
    cell_width: u32,
    cell_height: u32,
    registry: Registry,
    text_sizing: bool,
    help: bool,
}

impl<'a> App<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        document: &'a Document,
        prepared: PreparedImages,
        name: &str,
        width_cap: u16,
        images_enabled: bool,
        graphics: bool,
        max_image_rows: usize,
        cell_width: u32,
        cell_height: u32,
        theme: &'a Theme,
        text_sizing: bool,
    ) -> Self {
        let PreparedImages {
            images,
            pending,
            receiver,
        } = prepared;
        let image_by_id = images
            .values()
            .map(|asset| (asset.id, Arc::clone(asset)))
            .collect();
        Self {
            document,
            images,
            image_by_id,
            pending,
            remote_rx: receiver,
            failed_images: 0,
            theme,
            name: name.to_string(),
            lines: Vec::new(),
            scroll: 0,
            focus: 0,
            key_pending: None,
            pending_since: Instant::now(),
            search: Search::default(),
            toc: Toc::default(),
            links: Vec::new(),
            selected_link: None,
            jump_back: Vec::new(),
            jump_forward: Vec::new(),
            status_message: None,
            width_cap,
            article_width: usize::from(width_cap),
            screen_width: 80,
            images_enabled,
            graphics,
            max_image_rows,
            cell_width,
            cell_height,
            registry: Registry::new(),
            text_sizing,
            help: false,
        }
    }

    fn run(&mut self, mut rows: u16) -> Result<()> {
        let interrupt = Arc::new(AtomicBool::new(false));
        install_signal_handlers(&interrupt);

        let mut dirty = true;
        loop {
            if interrupt.load(Ordering::Relaxed) {
                return self.finish();
            }
            if self.key_pending.is_some() && self.pending_since.elapsed() > PENDING_TIMEOUT {
                self.key_pending = None;
                dirty = true;
            }
            if self.drain_remote() {
                self.reflow(self.screen_width, rows);
                dirty = true;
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
                            return self.finish();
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
                        self.reflow(columns, new_rows);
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

    /// Remove graphics before leaving the reader.
    fn finish(&mut self) -> Result<()> {
        if self.graphics {
            let mut stdout = io::stdout();
            stdout
                .write_all(self.registry.cleanup().as_bytes())
                .context("failed to delete image placements")?;
            stdout.flush().context("failed to flush graphics cleanup")?;
        }
        Ok(())
    }

    fn reflow(&mut self, columns: u16, rows: u16) {
        let focus_anchor = self.lines.get(self.focus).map(Line::plain_text);
        let scroll_anchor = self.visible_anchor();
        let (cell_width, cell_height) = cell_metrics();
        self.cell_width = cell_width;
        self.cell_height = cell_height;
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
                graphics: self.graphics,
                images: Some(&self.images),
                pending: Some(&self.pending),
                max_image_rows: viewport_image_rows(self.max_image_rows, rows),
                cell_width: self.cell_width,
                cell_height: self.cell_height,
                styled: true,
                theme: self.theme,
            },
        );
        self.lines = rendered.lines;
        if let Some(anchor) = focus_anchor {
            if let Some(index) = self.find_line(&anchor) {
                self.focus = index;
            }
        }
        if let Some(anchor) = scroll_anchor {
            if let Some(index) = self.find_line(&anchor) {
                self.scroll = index;
            }
        }
        self.set_focus(self.focus);
        self.rebuild_toc();
        self.rebuild_links();
        self.refresh_search();
        self.jump_back.clear();
        self.jump_forward.clear();
    }

    fn find_line(&self, anchor: &str) -> Option<usize> {
        self.lines
            .iter()
            .position(|line| line.plain_text().starts_with(anchor))
    }

    fn visible_anchor(&self) -> Option<String> {
        self.lines
            .iter()
            .skip(self.scroll)
            .find(|line| {
                !line.is_blank()
                    && !matches!(line.kind, LineKind::Graphic(_) | LineKind::Placeholder)
            })
            .map(|line| line.plain_text().chars().take(32).collect())
    }

    fn drain_remote(&mut self) -> bool {
        let mut results = Vec::new();
        let mut disconnected = false;
        if let Some(receiver) = &self.remote_rx {
            loop {
                match receiver.try_recv() {
                    Ok(result) => results.push(result),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if disconnected {
            self.remote_rx = None;
        }

        let changed = !results.is_empty();
        for result in results {
            self.apply_remote(result);
        }
        changed
    }

    fn apply_remote(&mut self, result: RemoteResult) {
        self.pending.remove(&result.source);
        match result.result {
            Ok(asset) => {
                let id = asset.id;
                let source = asset.source.clone();
                let asset = Arc::new(asset);
                self.images.insert(source, Arc::clone(&asset));
                self.image_by_id.insert(id, asset);
            }
            Err(_) => {
                self.failed_images = self.failed_images.saturating_add(1);
            }
        }
    }

    fn is_focusable(line: &Line) -> bool {
        !line.is_blank() && !matches!(line.kind, LineKind::Graphic(_) | LineKind::Placeholder)
    }

    fn find_focusable_forward(lines: &[Line], start: usize) -> Option<usize> {
        lines
            .iter()
            .enumerate()
            .skip(start.min(lines.len()))
            .find(|(_, line)| Self::is_focusable(line))
            .map(|(index, _)| index)
    }

    fn find_focusable_backward(lines: &[Line], start: usize) -> Option<usize> {
        if lines.is_empty() {
            return None;
        }
        let start = start.min(lines.len().saturating_sub(1));
        (0..=start)
            .rev()
            .find(|&index| Self::is_focusable(&lines[index]))
    }

    fn set_focus(&mut self, index: usize) {
        if self.lines.is_empty() {
            self.focus = 0;
            return;
        }
        let index = index.min(self.lines.len().saturating_sub(1));
        if let Some(focus) = Self::find_focusable_forward(&self.lines, index)
            .or_else(|| Self::find_focusable_backward(&self.lines, index))
        {
            self.focus = focus;
        }
    }

    fn first_focusable(&self) -> usize {
        Self::find_focusable_forward(&self.lines, 0).unwrap_or(0)
    }

    fn last_focusable(&self) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        Self::find_focusable_backward(&self.lines, self.lines.len().saturating_sub(1)).unwrap_or(0)
    }

    fn ensure_focus_visible(&mut self, content_height: usize) {
        if self.lines.is_empty() || content_height == 0 {
            return;
        }
        if self.focus < self.scroll {
            self.scroll = self.focus;
        } else if self.focus >= self.scroll.saturating_add(content_height) {
            self.scroll = self.focus.saturating_add(1).saturating_sub(content_height);
        }
        self.scroll = self.scroll.min(self.max_scroll(content_height));
    }

    fn move_focus(&mut self, delta: isize, content_height: usize) {
        self.focus = focus_after_move(&self.lines, self.focus, delta);
        self.ensure_focus_visible(content_height);
    }

    fn scroll_view(&mut self, delta: isize, content_height: usize) {
        let max_scroll = self.max_scroll(content_height);
        if delta >= 0 {
            self.scroll = self.scroll.saturating_add(delta as usize).min(max_scroll);
        } else {
            self.scroll = self.scroll.saturating_sub((-delta) as usize);
        }

        if self.focus < self.scroll {
            if let Some(focus) = Self::find_focusable_forward(&self.lines, self.scroll) {
                self.focus = focus;
            }
        } else if self.focus >= self.scroll.saturating_add(content_height) {
            if let Some(focus) = Self::find_focusable_backward(
                &self.lines,
                self.scroll.saturating_add(content_height.saturating_sub(1)),
            ) {
                self.focus = focus;
            }
        }
    }

    fn next_paragraph_line(&self) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let mut index = self.focus.saturating_add(1);
        while index < self.lines.len() && !self.lines[index].is_blank() {
            index += 1;
        }
        while index < self.lines.len() && !Self::is_focusable(&self.lines[index]) {
            index += 1;
        }
        if index < self.lines.len() {
            index
        } else {
            self.last_focusable()
        }
    }

    fn previous_paragraph_line(&self) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let mut index = self.focus;
        while index > 0 && !self.lines[index - 1].is_blank() {
            index -= 1;
        }
        if index == 0 {
            return 0;
        }
        index -= 1;
        while index > 0 && self.lines[index].is_blank() {
            index -= 1;
        }
        while index > 0 && !self.lines[index - 1].is_blank() {
            index -= 1;
        }
        Self::find_focusable_forward(&self.lines, index).unwrap_or(index)
    }

    fn next_heading_line(&self) -> Option<usize> {
        self.lines
            .iter()
            .enumerate()
            .skip(self.focus.saturating_add(1))
            .find(|(_, line)| matches!(line.kind, LineKind::Heading(_)))
            .map(|(index, _)| index)
    }

    fn previous_heading_line(&self) -> Option<usize> {
        (0..self.focus)
            .rev()
            .find(|&index| matches!(self.lines[index].kind, LineKind::Heading(_)))
    }

    fn push_jump_location(&mut self, location: usize) {
        if location != self.focus {
            self.jump_back.push(location);
            self.jump_forward.clear();
        }
    }

    fn record_jump(&mut self, target: usize) {
        if target == self.focus {
            return;
        }
        self.push_jump_location(self.focus);
        self.set_focus(target);
    }

    fn jump_back(&mut self, content_height: usize) {
        if let Some(target) = self.jump_back.pop() {
            self.jump_forward.push(self.focus);
            self.set_focus(target);
            self.ensure_focus_visible(content_height);
        }
    }

    fn jump_forward(&mut self, content_height: usize) {
        if let Some(target) = self.jump_forward.pop() {
            self.jump_back.push(self.focus);
            self.set_focus(target);
            self.ensure_focus_visible(content_height);
        }
    }

    fn rebuild_toc(&mut self) {
        let mut entries = Vec::new();
        for (line_index, line) in self.lines.iter().enumerate() {
            if let LineKind::Heading(level) = line.kind {
                let title = line.plain_text().trim().to_string();
                if !title.is_empty() {
                    entries.push(TocEntry {
                        level,
                        title,
                        line: line_index,
                    });
                }
            }
        }
        let current_line = self.focus;
        self.toc.entries = entries;
        self.toc.index = self
            .toc
            .entries
            .iter()
            .position(|entry| entry.line >= current_line)
            .unwrap_or_else(|| self.toc.entries.len().saturating_sub(1));
        if self.toc.entries.is_empty() {
            self.toc.open = false;
        }
    }

    fn rebuild_links(&mut self) {
        let mut links = Vec::new();
        for (line_index, line) in self.lines.iter().enumerate() {
            if matches!(line.kind, LineKind::Graphic(_)) {
                continue;
            }
            let mut offset = 0_usize;
            for span in &line.spans {
                let length = span.text.chars().count();
                if let Some(url) = &span.link {
                    links.push(LinkRef {
                        line: line_index,
                        start: offset,
                        end: offset.saturating_add(length),
                        url: url.clone(),
                    });
                }
                offset = offset.saturating_add(length);
            }
        }
        self.links = links;
        if self
            .selected_link
            .is_some_and(|index| index >= self.links.len())
        {
            self.selected_link = None;
        }
    }

    fn refresh_search(&mut self) {
        let Some(matcher) = &self.search.matcher else {
            self.search.matches.clear();
            self.search.current = None;
            return;
        };
        self.search.matches = compute_matches(&self.lines, matcher);
        if self.search.matches.is_empty() {
            self.search.current = None;
        } else if let Some(current) = self.search.current {
            self.search.current = Some(current.min(self.search.matches.len() - 1));
        }
    }

    fn open_search(&mut self, direction: Direction, content_height: usize) {
        self.search.active = true;
        self.search.query.clear();
        self.search.direction = Some(direction);
        self.search.matcher = None;
        self.search.matches.clear();
        self.search.current = None;
        self.search.highlight = false;
        self.search.saved_focus = self.focus;
        self.search.saved_scroll = self.scroll;
        self.ensure_focus_visible(content_height);
    }

    fn update_search(&mut self, content_height: usize) {
        if self.search.query.is_empty() {
            self.search.matcher = None;
            self.search.matches.clear();
            self.search.current = None;
            self.search.highlight = false;
            self.set_focus(self.search.saved_focus);
            self.scroll = self.search.saved_scroll;
            self.ensure_focus_visible(content_height);
            return;
        }

        let direction = self.search.direction.unwrap_or(Direction::Forward);
        self.search.matcher = build_matcher(&self.search.query);
        self.refresh_search();
        if self.search.matches.is_empty() {
            self.set_focus(self.search.saved_focus);
            self.scroll = self.search.saved_scroll;
            return;
        }
        self.search.highlight = true;
        let index = choose_match(&self.search.matches, self.search.saved_focus, direction);
        self.search_jump(index, content_height, false);
    }

    fn search_jump(&mut self, index: usize, content_height: usize, record: bool) {
        let Some(match_ref) = self.search.matches.get(index).copied() else {
            return;
        };
        if record {
            self.record_jump(match_ref.line);
        } else {
            self.set_focus(match_ref.line);
        }
        self.search.current = Some(index);
        self.center_focus(content_height);
    }

    fn search_step(&mut self, direction: Direction, content_height: usize) {
        if self.search.matches.is_empty() {
            return;
        }
        let next = match self.search.current {
            Some(current) => step_index(&self.search.matches, current, direction),
            None => choose_match(&self.search.matches, self.focus, direction),
        };
        self.search_jump(next, content_height, true);
    }

    fn cancel_search(&mut self, content_height: usize) {
        self.search.active = false;
        self.search.query.clear();
        self.search.matcher = None;
        self.search.matches.clear();
        self.search.current = None;
        self.search.highlight = false;
        self.set_focus(self.search.saved_focus);
        self.scroll = self.search.saved_scroll;
        self.ensure_focus_visible(content_height);
    }

    fn accept_search(&mut self) {
        self.search.active = false;
        self.search.highlight = !self.search.matches.is_empty();
        if self.focus != self.search.saved_focus {
            self.push_jump_location(self.search.saved_focus);
        }
    }

    fn clear_search(&mut self) {
        self.search.active = false;
        self.search.query.clear();
        self.search.matcher = None;
        self.search.matches.clear();
        self.search.current = None;
        self.search.highlight = false;
    }

    fn center_focus(&mut self, content_height: usize) {
        if content_height == 0 {
            return;
        }
        self.scroll = self
            .focus
            .saturating_sub(content_height / 2)
            .min(self.max_scroll(content_height));
        self.ensure_focus_visible(content_height);
    }

    fn open_toc(&mut self) {
        if self.toc.entries.is_empty() {
            return;
        }
        self.toc.open = true;
        self.toc.index = self
            .toc
            .entries
            .iter()
            .position(|entry| entry.line >= self.focus)
            .unwrap_or_else(|| self.toc.entries.len().saturating_sub(1));
    }

    fn toc_move(&mut self, delta: isize) {
        if self.toc.entries.is_empty() {
            return;
        }
        let current = self.toc.index as isize;
        let next = (current + delta).clamp(0, self.toc.entries.len().saturating_sub(1) as isize);
        self.toc.index = next as usize;
    }

    fn toc_accept(&mut self, content_height: usize) {
        if let Some(entry) = self.toc.entries.get(self.toc.index).cloned() {
            self.toc.open = false;
            self.record_jump(entry.line);
            self.ensure_focus_visible(content_height);
        }
    }

    fn cycle_link(&mut self, direction: Direction, content_height: usize) {
        if self.links.is_empty() {
            return;
        }
        let next = match self.selected_link {
            Some(current) => match direction {
                Direction::Forward => (current + 1) % self.links.len(),
                Direction::Backward => (current + self.links.len() - 1) % self.links.len(),
            },
            None => match direction {
                Direction::Forward => 0,
                Direction::Backward => self.links.len().saturating_sub(1),
            },
        };
        self.selected_link = Some(next);
        let link = self.links[next].clone();
        self.set_focus(link.line);
        self.ensure_focus_visible(content_height);
        self.status_message = Some(link.url);
    }

    fn focus_link_url(&self) -> Option<&str> {
        if let Some(index) = self.selected_link {
            if let Some(link) = self.links.get(index) {
                if link.line == self.focus {
                    return Some(link.url.as_str());
                }
            }
        }
        self.links
            .iter()
            .find(|link| link.line == self.focus)
            .map(|link| link.url.as_str())
    }

    fn open_focus_link(&mut self) -> Result<()> {
        let Some(url) = self.focus_link_url().map(ToString::to_string) else {
            self.status_message = Some("no link on this line".to_string());
            return Ok(());
        };
        self.status_message = Some(format!("opening {url}"));
        open_url(&url)
    }

    fn render_line(&self, line_index: usize) -> Line {
        let line = &self.lines[line_index];
        let mut highlights = Vec::new();

        if self.search.highlight {
            for (index, match_ref) in self.search.matches.iter().enumerate() {
                if match_ref.line == line_index {
                    let style = if Some(index) == self.search.current {
                        TextStyle {
                            fg: Some(self.theme.search_fg),
                            bg: Some(self.theme.link),
                            bold: true,
                            ..TextStyle::default()
                        }
                    } else {
                        TextStyle {
                            fg: Some(self.theme.search_fg),
                            bg: Some(self.theme.search_bg),
                            ..TextStyle::default()
                        }
                    };
                    highlights.push(Highlight {
                        start: match_ref.start,
                        end: match_ref.end,
                        style,
                    });
                }
            }
        }

        if let Some(selected) = self.selected_link {
            if let Some(link) = self.links.get(selected) {
                if link.line == line_index {
                    highlights.push(Highlight {
                        start: link.start,
                        end: link.end,
                        style: TextStyle {
                            fg: Some(self.theme.search_fg),
                            bg: Some(self.theme.link),
                            bold: true,
                            underline: true,
                            ..TextStyle::default()
                        },
                    });
                }
            }
        }

        apply_highlights(line, &highlights)
    }

    fn draw(&mut self, rows: u16) -> Result<()> {
        let mut stdout = io::stdout();
        let content_height = usize::from(rows.saturating_sub(1));
        let max_scroll = self.max_scroll(content_height);
        let scroll = self.scroll.min(max_scroll);

        // `ClearType::All` (ESC[2J) also clears Kitty images. Clear each line
        // instead so placements survive redraws and resize reflow.
        for row in 0..content_height {
            queue!(
                stdout,
                MoveTo(0, u16::try_from(row).unwrap_or(u16::MAX)),
                Clear(ClearType::CurrentLine)
            )?;
        }
        let left = usize::from(self.screen_width).saturating_sub(self.article_width) / 2;
        let mut screen_row = 0;
        let mut line_index = scroll;
        while screen_row < content_height && line_index < self.lines.len() {
            let line = &self.lines[line_index];
            if let LineKind::Graphic(cell) = line.kind {
                let remaining = usize::from(cell.rows.saturating_sub(cell.row_offset));
                let visible_rows = remaining.min(content_height - screen_row);
                if visible_rows > 0 {
                    self.paint_graphic(&mut stdout, cell, remaining, left, screen_row)?;
                }
                screen_row += visible_rows.max(1);
                line_index += visible_rows.max(1);
                continue;
            }

            let rendered = self.render_line(line_index);
            let text = paint::paint_line(&rendered, self.theme, true, self.text_sizing, false);
            queue!(stdout, MoveTo(left as u16, screen_row as u16), Print(text))?;
            let advance = if self.text_sizing && line.scale > 1 {
                usize::from(line.scale)
            } else {
                1
            };
            screen_row += advance;
            line_index += advance;
        }

        for command in self.registry.finish_frame() {
            queue!(stdout, Print(command))?;
        }

        if self.toc.open {
            draw_toc(&mut stdout, self.screen_width, rows, &self.toc, self.theme)?;
        }

        if self.help {
            draw_help(&mut stdout, self.screen_width, rows)?;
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

    fn paint_graphic(
        &mut self,
        stdout: &mut io::Stdout,
        cell: GraphicCell,
        image_rows: usize,
        left: usize,
        screen_row: usize,
    ) -> Result<()> {
        let Some(asset) = self.image_by_id.get(&cell.image_id) else {
            return Ok(());
        };
        for command in self.registry.transmit(asset.id, asset.png.as_slice()) {
            queue!(stdout, Print(command))?;
        }

        let source = crop_rect(asset.as_ref(), cell, image_rows);
        let placement = kitty::place(
            cell.image_id,
            cell.placement_id,
            cell.columns,
            u16::try_from(image_rows).unwrap_or(cell.rows),
            source,
            -1,
        );
        self.registry.mark_visible(cell.image_id, cell.placement_id);
        queue!(
            stdout,
            MoveTo(
                u16::try_from(left + usize::from(cell.left)).unwrap_or(u16::MAX),
                u16::try_from(screen_row).unwrap_or(u16::MAX)
            ),
            Print(placement)
        )?;
        Ok(())
    }

    fn status(&self, max_scroll: usize, scroll: usize) -> String {
        if self.search.active {
            let prefix = match self.search.direction {
                Some(Direction::Backward) => "?",
                _ => "/",
            };
            let count = self
                .search
                .current
                .map(|current| {
                    format!(
                        " [{}/{}]",
                        current.saturating_add(1),
                        self.search.matches.len()
                    )
                })
                .unwrap_or_default();
            return format!(
                " {prefix}{}{count}▌  Enter accept  Esc cancel ",
                self.search.query
            );
        }

        if self.toc.open {
            return " TOC  j/k select  Enter jump  Esc close ".to_string();
        }

        if self.help {
            return " help  F1 / Esc close ".to_string();
        }

        let name = Path::new(&self.name)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(self.name.as_str());
        let name = truncate_to_width(name, 24);
        let percent = scroll
            .saturating_mul(100)
            .checked_div(max_scroll)
            .unwrap_or(100);
        let mut status = format!(
            " {}  {}%  {}:{} ",
            name,
            percent.min(100),
            self.focus.saturating_add(1),
            self.lines.len()
        );
        if let Some(pending) = self.key_pending {
            status.push_str(&format!("[{}] ", pending_label(pending)));
        }
        if self.search.highlight && !self.search.matches.is_empty() {
            let current = self.search.current.unwrap_or(0).saturating_add(1);
            status.push_str(&format!(
                "/{} [{}/{}]  ",
                self.search.query,
                current,
                self.search.matches.len()
            ));
        }
        if let Some(message) = &self.status_message {
            status.push_str(message);
            status.push_str("  ");
        }
        if !self.pending.is_empty() {
            status.push_str(&format!("{} loading  ", self.pending.len()));
        }
        if self.failed_images > 0 {
            status.push_str(&format!("{} image failed  ", self.failed_images));
        }
        if self.images_enabled && !self.graphics {
            status.push_str("images: text only  ");
        }
        status.push_str("F1 help ");
        status
    }

    fn max_scroll(&self, content_height: usize) -> usize {
        self.lines.len().saturating_sub(content_height)
    }

    fn handle_key(&mut self, key: KeyEvent, rows: u16) -> bool {
        let content_height = usize::from(rows.saturating_sub(1)).max(1);

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return true;
        }

        if self.search.active {
            self.handle_search_key(key, content_height);
            return false;
        }

        if self.toc.open {
            return self.handle_toc_key(key, content_height);
        }

        if self.help {
            match key.code {
                KeyCode::F(1) | KeyCode::Char('?') | KeyCode::Esc => self.help = false,
                KeyCode::Char('q') => return true,
                _ => {}
            }
            return false;
        }

        if let Some(pending) = self.key_pending.take() {
            if self.pending_since.elapsed() <= PENDING_TIMEOUT
                && self.handle_pending(pending, key, content_height)
            {
                return false;
            }
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => {
                    let step = (content_height / 2).max(HALF_PAGE_MIN);
                    self.move_focus(step as isize, content_height);
                }
                KeyCode::Char('u') => {
                    let step = (content_height / 2).max(HALF_PAGE_MIN);
                    self.move_focus(-(step as isize), content_height);
                }
                KeyCode::Char('f') => {
                    self.move_focus(content_height as isize, content_height);
                }
                KeyCode::Char('b') => {
                    self.move_focus(-(content_height as isize), content_height);
                }
                KeyCode::Char('e') => self.scroll_view(1, content_height),
                KeyCode::Char('y') => self.scroll_view(-1, content_height),
                KeyCode::Char('o') => self.jump_back(content_height),
                KeyCode::Char('i') => self.jump_forward(content_height),
                _ => {}
            }
            return false;
        }

        self.status_message = None;

        match key.code {
            KeyCode::Char('q') => return true,
            KeyCode::Esc => {
                if self.search.highlight || !self.search.matches.is_empty() {
                    self.clear_search();
                } else if self.selected_link.is_some() {
                    self.selected_link = None;
                }
            }
            KeyCode::F(1) => self.help = true,
            KeyCode::Char('?') => self.open_search(Direction::Backward, content_height),
            KeyCode::Char('/') => self.open_search(Direction::Forward, content_height),
            KeyCode::Char('n') => {
                let direction = self.search.direction.unwrap_or(Direction::Forward);
                self.search_step(direction, content_height);
            }
            KeyCode::Char('N') => {
                let direction = match self.search.direction {
                    Some(Direction::Forward) => Direction::Backward,
                    Some(Direction::Backward) => Direction::Forward,
                    None => Direction::Forward,
                };
                self.search_step(direction, content_height);
            }
            KeyCode::Char('g') => {
                self.key_pending = Some(Pending::G);
                self.pending_since = Instant::now();
            }
            KeyCode::Char('z') => {
                self.key_pending = Some(Pending::Z);
                self.pending_since = Instant::now();
            }
            KeyCode::Char(']') => {
                self.key_pending = Some(Pending::NextBracket);
                self.pending_since = Instant::now();
            }
            KeyCode::Char('[') => {
                self.key_pending = Some(Pending::PrevBracket);
                self.pending_since = Instant::now();
            }
            KeyCode::Char('j') | KeyCode::Down => self.move_focus(1, content_height),
            KeyCode::Char('k') | KeyCode::Up => self.move_focus(-1, content_height),
            KeyCode::PageDown | KeyCode::Char(' ') => {
                self.move_focus(content_height as isize, content_height);
            }
            KeyCode::PageUp => {
                self.move_focus(-(content_height as isize), content_height);
            }
            KeyCode::Char('G') | KeyCode::End => {
                let target = self.last_focusable();
                self.record_jump(target);
                self.ensure_focus_visible(content_height);
            }
            KeyCode::Home => {
                let target = self.first_focusable();
                self.record_jump(target);
                self.ensure_focus_visible(content_height);
            }
            KeyCode::Char(c @ ('H' | 'M' | 'L')) => {
                self.focus_visible(c, content_height);
            }
            KeyCode::Char('{') => {
                let target = self.previous_paragraph_line();
                self.record_jump(target);
                self.ensure_focus_visible(content_height);
            }
            KeyCode::Char('}') => {
                let target = self.next_paragraph_line();
                self.record_jump(target);
                self.ensure_focus_visible(content_height);
            }
            KeyCode::Char('t') => self.open_toc(),
            KeyCode::Tab => self.cycle_link(Direction::Forward, content_height),
            KeyCode::BackTab => self.cycle_link(Direction::Backward, content_height),
            KeyCode::Enter | KeyCode::Char('o') => {
                if let Err(error) = self.open_focus_link() {
                    self.status_message = Some(format!("open failed: {error:#}"));
                }
            }
            _ => {}
        }

        false
    }

    fn handle_search_key(&mut self, key: KeyEvent, content_height: usize) {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('u') => {
                    self.search.query.clear();
                    self.update_search(content_height);
                }
                KeyCode::Char('w') => {
                    while self.search.query.ends_with(char::is_whitespace) {
                        self.search.query.pop();
                    }
                    while self
                        .search
                        .query
                        .chars()
                        .last()
                        .is_some_and(|character| !character.is_whitespace())
                    {
                        self.search.query.pop();
                    }
                    self.update_search(content_height);
                }
                _ => {}
            }
            return;
        }

        match key.code {
            KeyCode::Char(character) if !character.is_control() => {
                self.search.query.push(character);
                self.update_search(content_height);
            }
            KeyCode::Backspace => {
                self.search.query.pop();
                self.update_search(content_height);
            }
            KeyCode::Enter => self.accept_search(),
            KeyCode::Esc => self.cancel_search(content_height),
            _ => {}
        }
    }

    fn handle_toc_key(&mut self, key: KeyEvent, content_height: usize) -> bool {
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.toc_move(1),
            KeyCode::Char('k') | KeyCode::Up => self.toc_move(-1),
            KeyCode::PageDown => self.toc_move(10),
            KeyCode::PageUp => self.toc_move(-10),
            KeyCode::Enter => self.toc_accept(content_height),
            KeyCode::Char('t') | KeyCode::Esc => self.toc.open = false,
            KeyCode::Char('q') => return true,
            _ => {}
        }
        false
    }

    fn handle_pending(&mut self, pending: Pending, key: KeyEvent, content_height: usize) -> bool {
        self.status_message = None;
        match (pending, key.code) {
            (Pending::G, KeyCode::Char('g')) => {
                let target = self.first_focusable();
                self.record_jump(target);
                self.ensure_focus_visible(content_height);
                true
            }
            (Pending::G, KeyCode::Char('?')) => {
                self.help = true;
                true
            }
            (Pending::G, KeyCode::Char('x')) => {
                if let Err(error) = self.open_focus_link() {
                    self.status_message = Some(format!("open failed: {error:#}"));
                }
                true
            }
            (Pending::Z, KeyCode::Char(character @ ('t' | 'z' | 'b'))) => {
                self.place_focus(character, content_height);
                true
            }
            (Pending::NextBracket, KeyCode::Char('h')) => {
                if let Some(target) = self.next_heading_line() {
                    self.record_jump(target);
                    self.ensure_focus_visible(content_height);
                }
                true
            }
            (Pending::PrevBracket, KeyCode::Char('h')) => {
                if let Some(target) = self.previous_heading_line() {
                    self.record_jump(target);
                    self.ensure_focus_visible(content_height);
                }
                true
            }
            (Pending::NextBracket, KeyCode::Char('l')) => {
                self.cycle_link(Direction::Forward, content_height);
                true
            }
            (Pending::PrevBracket, KeyCode::Char('l')) => {
                self.cycle_link(Direction::Backward, content_height);
                true
            }
            _ => false,
        }
    }

    fn focus_visible(&mut self, position: char, content_height: usize) {
        if self.lines.is_empty() || content_height == 0 {
            return;
        }
        let start = self.scroll;
        let middle = start.saturating_add(content_height / 2);
        let end = start
            .saturating_add(content_height)
            .saturating_sub(1)
            .min(self.lines.len().saturating_sub(1));
        let target = match position {
            'H' => Self::find_focusable_forward(&self.lines, start),
            'M' => Self::find_focusable_forward(&self.lines, middle)
                .or_else(|| Self::find_focusable_backward(&self.lines, middle)),
            'L' => Self::find_focusable_backward(&self.lines, end),
            _ => None,
        };
        if let Some(target) = target {
            self.record_jump(target);
            self.ensure_focus_visible(content_height);
        }
    }

    fn place_focus(&mut self, position: char, content_height: usize) {
        if content_height == 0 {
            return;
        }
        let target = match position {
            't' => self.focus,
            'z' => self.focus.saturating_sub(content_height / 2),
            'b' => self.focus.saturating_sub(content_height.saturating_sub(1)),
            _ => return,
        };
        self.scroll = target.min(self.max_scroll(content_height));
        self.ensure_focus_visible(content_height);
    }

    fn handle_mouse(&mut self, mouse: MouseEvent, rows: u16) -> bool {
        let content_height = usize::from(rows.saturating_sub(1)).max(1);

        match mouse.kind {
            MouseEventKind::ScrollDown => {
                self.scroll_view(1, content_height);
                true
            }
            MouseEventKind::ScrollUp => {
                self.scroll_view(-1, content_height);
                true
            }
            MouseEventKind::Down(MouseButton::Left) if mouse.row < rows.saturating_sub(1) => {
                let target = self
                    .scroll
                    .saturating_add(usize::from(mouse.row))
                    .min(self.lines.len().saturating_sub(1));
                self.record_jump(target);
                self.set_focus(target);
                self.ensure_focus_visible(content_height);
                if let Some(index) = self.links.iter().position(|link| link.line == self.focus) {
                    self.selected_link = Some(index);
                    if let Err(error) = self.open_focus_link() {
                        self.status_message = Some(format!("open failed: {error:#}"));
                    }
                }
                true
            }
            _ => false,
        }
    }
}

fn viewport_image_rows(config_max: usize, rows: u16) -> usize {
    let content_height = usize::from(rows.saturating_sub(1)).max(1);
    let viewport_cap = (content_height * 3 / 5).max(1);
    config_max.min(viewport_cap).max(1)
}

fn focus_after_move(lines: &[Line], from: usize, delta: isize) -> usize {
    let target = if delta >= 0 {
        from.saturating_add(delta as usize)
    } else {
        from.saturating_sub((-delta) as usize)
    };
    let found = if delta >= 0 {
        App::find_focusable_forward(lines, target)
    } else {
        App::find_focusable_backward(lines, target)
    };
    found.unwrap_or(from)
}

fn pending_label(pending: Pending) -> &'static str {
    match pending {
        Pending::G => "g",
        Pending::Z => "z",
        Pending::NextBracket => "]",
        Pending::PrevBracket => "[",
    }
}

fn build_matcher(query: &str) -> Option<Regex> {
    if query.is_empty() {
        return None;
    }
    let case_insensitive = !query.chars().any(char::is_uppercase);
    RegexBuilder::new(&regex::escape(query))
        .case_insensitive(case_insensitive)
        .build()
        .ok()
}

fn compute_matches(lines: &[Line], matcher: &Regex) -> Vec<Match> {
    let mut matches = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        if matches!(line.kind, LineKind::Graphic(_) | LineKind::Placeholder) {
            continue;
        }
        let text = line.plain_text();
        for matched in matcher.find_iter(&text) {
            let start = text[..matched.start()].chars().count();
            let end = start + text[matched.start()..matched.end()].chars().count();
            matches.push(Match {
                line: line_index,
                start,
                end,
            });
        }
    }
    matches
}

fn choose_match(matches: &[Match], focus: usize, direction: Direction) -> usize {
    match direction {
        Direction::Forward => matches
            .iter()
            .position(|match_ref| match_ref.line >= focus)
            .unwrap_or(0),
        Direction::Backward => matches
            .iter()
            .rposition(|match_ref| match_ref.line <= focus)
            .unwrap_or_else(|| matches.len().saturating_sub(1)),
    }
}

fn step_index(matches: &[Match], current: usize, direction: Direction) -> usize {
    if matches.is_empty() {
        return 0;
    }
    match direction {
        Direction::Forward => (current + 1) % matches.len(),
        Direction::Backward => (current + matches.len() - 1) % matches.len(),
    }
}

fn apply_highlights(line: &Line, highlights: &[Highlight]) -> Line {
    if highlights.is_empty() {
        return line.clone();
    }

    let mut spans = Vec::new();
    let mut offset = 0_usize;
    for span in &line.spans {
        let length = span.text.chars().count();
        if length == 0 {
            continue;
        }
        let span_start = offset;
        let mut current_style = span.style;
        let mut current_text = String::new();

        for (index, character) in span.text.chars().enumerate() {
            let position = span_start.saturating_add(index);
            let mut style = span.style;
            if let Some(highlight) = highlights
                .iter()
                .rev()
                .find(|highlight| position >= highlight.start && position < highlight.end)
            {
                if let Some(fg) = highlight.style.fg {
                    style.fg = Some(fg);
                }
                if let Some(bg) = highlight.style.bg {
                    style.bg = Some(bg);
                }
                style.bold |= highlight.style.bold;
                style.italic |= highlight.style.italic;
                style.underline |= highlight.style.underline;
                style.dim |= highlight.style.dim;
                style.strike |= highlight.style.strike;
            }

            if style != current_style && !current_text.is_empty() {
                spans.push(Span {
                    text: std::mem::take(&mut current_text),
                    style: current_style,
                    link: span.link.clone(),
                });
                current_style = style;
            } else if current_text.is_empty() {
                current_style = style;
            }
            current_text.push(character);
        }

        if !current_text.is_empty() {
            spans.push(Span {
                text: current_text,
                style: current_style,
                link: span.link.clone(),
            });
        }
        offset = offset.saturating_add(length);
    }

    Line::new(spans, line.kind, line.scale)
}

fn open_url(url: &str) -> Result<()> {
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:"))
    {
        anyhow::bail!("unsupported link scheme");
    }

    #[cfg(target_os = "macos")]
    let opener = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let opener = "xdg-open";
    #[cfg(not(unix))]
    anyhow::bail!("opening links is not supported on this platform");

    #[cfg(unix)]
    {
        let status = std::process::Command::new(opener)
            .arg(url)
            .status()
            .context("failed to launch the link opener")?;
        if !status.success() {
            anyhow::bail!("link opener exited with {status}");
        }
        Ok(())
    }
}

fn crop_rect(asset: &ImageAsset, cell: GraphicCell, visible_rows: usize) -> Option<SourceRect> {
    let total_rows = usize::from(cell.rows);
    if total_rows == 0 || (cell.row_offset == 0 && visible_rows >= total_rows) {
        return None;
    }

    let offset = usize::from(cell.row_offset);
    let end = offset.saturating_add(visible_rows).min(total_rows);
    let pixel_height = u64::from(asset.pixel_height);
    let start_y = pixel_height.saturating_mul(offset as u64) / total_rows as u64;
    let end_y = pixel_height.saturating_mul(end as u64) / total_rows as u64;
    let height = end_y.saturating_sub(start_y).max(1);

    Some(SourceRect {
        x: 0,
        y: u32::try_from(start_y).unwrap_or(u32::MAX),
        width: asset.pixel_width,
        height: u32::try_from(height).unwrap_or(u32::MAX),
    })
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

fn cell_metrics() -> (u32, u32) {
    if let Ok(size) = terminal::window_size() {
        if size.columns > 0 && size.rows > 0 && size.width > 0 && size.height > 0 {
            let width = u32::from(size.width) / u32::from(size.columns);
            let height = u32::from(size.height) / u32::from(size.rows);
            if width > 0 && height > 0 {
                return (width, height);
            }
        }
    }
    (CELL_WIDTH, CELL_HEIGHT)
}

const HELP_LINES: &[&str] = &[
    "mdr — reader help",
    "",
    "j / k, arrows    focus one line",
    "Ctrl-d / Ctrl-u  half page",
    "Ctrl-f / Ctrl-b  page",
    "Ctrl-e / Ctrl-y  scroll one line",
    "gg / G           first / last line",
    "H / M / L        viewport top/middle/bottom",
    "zt / zz / zb     focus to top/center/bottom",
    "{ / }            previous / next paragraph",
    "]h / [h          next / previous heading",
    "/ / ?            search forward / backward",
    "n / N            next / previous match",
    "Tab / Shift-Tab  cycle links",
    "Enter / o / gx   open link",
    "Ctrl-o / Ctrl-i  jump back / forward",
    "t                table of contents",
    "F1 / g?          help",
    "q / Ctrl-C       quit",
];

fn draw_toc(
    stdout: &mut io::Stdout,
    screen_width: u16,
    rows: u16,
    toc: &Toc,
    theme: &Theme,
) -> Result<()> {
    let content_height = usize::from(rows.saturating_sub(1));
    let screen_width = usize::from(screen_width);
    let width = screen_width.saturating_sub(4).min(72);
    if toc.entries.is_empty() || content_height < 4 || width < 24 {
        return Ok(());
    }

    let inner = width - 4;
    let visible = content_height.saturating_sub(2).min(toc.entries.len());
    let height = visible + 2;
    let left = (screen_width - width) / 2;
    let top = (content_height - height) / 2;
    let start = if toc.entries.len() > visible {
        toc.index
            .saturating_sub(visible / 2)
            .min(toc.entries.len().saturating_sub(visible))
    } else {
        0
    };
    let top_border = format!("┌{}┐", "─".repeat(width - 2));
    let bottom_border = format!("└{}┘", "─".repeat(width - 2));

    for row in 0..height {
        let text = if row == 0 {
            top_border.clone()
        } else if row + 1 == height {
            bottom_border.clone()
        } else {
            let entry_index = start.saturating_add(row - 1);
            let entry = &toc.entries[entry_index];
            let indent = "  ".repeat(usize::from(entry.level.saturating_sub(1)));
            let title = format!("{indent}{}", entry.title);
            let title = truncate_to_width(&title, inner);
            let padding = inner.saturating_sub(UnicodeWidthStr::width(title.as_str()));
            format!("│ {title}{} │", " ".repeat(padding))
        };

        let selected = row > 0 && row + 1 < height && start + row - 1 == toc.index;
        let (foreground, background) = if selected {
            (theme.search_fg, theme.link)
        } else {
            (theme.body, theme.code_bg)
        };
        queue!(
            stdout,
            MoveTo(
                u16::try_from(left).unwrap_or(u16::MAX),
                u16::try_from(top + row).unwrap_or(u16::MAX)
            ),
            SetBackgroundColor(Color::Rgb {
                r: background.r,
                g: background.g,
                b: background.b,
            }),
            SetForegroundColor(Color::Rgb {
                r: foreground.r,
                g: foreground.g,
                b: foreground.b,
            })
        )?;
        if selected {
            queue!(stdout, SetAttribute(Attribute::Bold))?;
        }
        queue!(stdout, Print(text), SetAttribute(Attribute::Reset))?;
    }
    Ok(())
}

fn draw_help(stdout: &mut io::Stdout, screen_width: u16, rows: u16) -> Result<()> {
    let content_height = usize::from(rows.saturating_sub(1));
    let screen_width = usize::from(screen_width);
    let width = screen_width.saturating_sub(4).min(60);
    let max_lines = content_height.saturating_sub(2);
    let lines = &HELP_LINES[..HELP_LINES.len().min(max_lines)];
    let height = lines.len() + 2;
    if width < 24 || height < 3 {
        return Ok(());
    }

    let inner = width - 4;
    let left = (screen_width - width) / 2;
    let top = (content_height - height) / 2;
    let top_border = format!("┌{}┐", "─".repeat(width - 2));
    let bottom_border = format!("└{}┘", "─".repeat(width - 2));

    for row in 0..height {
        let text = if row == 0 {
            top_border.clone()
        } else if row + 1 == height {
            bottom_border.clone()
        } else {
            let line = lines[row - 1];
            let line: String = line.chars().take(inner).collect();
            let padding = inner.saturating_sub(UnicodeWidthStr::width(line.as_str()));
            format!("│ {line}{} │", " ".repeat(padding))
        };
        queue!(
            stdout,
            MoveTo(
                u16::try_from(left).unwrap_or(u16::MAX),
                u16::try_from(top + row).unwrap_or(u16::MAX)
            ),
            SetAttribute(Attribute::Reverse),
            Print(text),
            SetAttribute(Attribute::Reset)
        )?;
    }
    Ok(())
}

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

#[cfg(test)]
mod tests {
    use super::{
        Direction, Highlight, Match, apply_highlights, build_matcher, choose_match,
        compute_matches, crop_rect, focus_after_move, open_url, step_index, viewport_image_rows,
    };
    use crate::{
        image::ImageAsset,
        layout::{GraphicCell, Line, LineKind, Span, TextStyle},
    };

    fn line(text: &str) -> Line {
        Line::new(
            vec![Span::new(text, TextStyle::default())],
            LineKind::Normal,
            1,
        )
    }

    fn asset() -> ImageAsset {
        ImageAsset {
            id: 1,
            source: "pic.png".to_string(),
            pixel_width: 320,
            pixel_height: 200,
            png: Vec::new(),
            caption: "pic".to_string(),
        }
    }

    fn cell(row_offset: u16, rows: u16) -> GraphicCell {
        GraphicCell {
            image_id: 1,
            placement_id: 1,
            columns: 20,
            rows,
            row_offset,
            left: 0,
        }
    }

    #[test]
    fn full_visibility_has_no_crop() {
        assert!(crop_rect(&asset(), cell(0, 10), 10).is_none());
    }

    #[test]
    fn partial_visibility_crops_by_row_proportion() {
        let source = crop_rect(&asset(), cell(5, 10), 5);
        let source = source.expect("crop");
        assert_eq!(source.y, 100);
        assert_eq!(source.height, 100);
    }

    #[test]
    fn search_is_smartcase() {
        let lower = build_matcher("alpha").expect("matcher");
        assert!(lower.is_match("ALPHA"));
        let upper = build_matcher("Alpha").expect("matcher");
        assert!(upper.is_match("Alpha"));
        assert!(!upper.is_match("alpha"));
    }

    #[test]
    fn computes_matches_and_steps_with_wrap() {
        let lines = vec![line("alpha beta alpha")];
        let matcher = build_matcher("alpha").expect("matcher");
        let matches = compute_matches(&lines, &matcher);
        assert_eq!(matches.len(), 2);
        assert_eq!(
            matches[0],
            Match {
                line: 0,
                start: 0,
                end: 5
            }
        );
        assert_eq!(matches[1].start, 11);

        assert_eq!(choose_match(&matches, 0, Direction::Forward), 0);
        assert_eq!(choose_match(&matches, 0, Direction::Backward), 1);
        assert_eq!(step_index(&matches, 0, Direction::Forward), 1);
        assert_eq!(step_index(&matches, 1, Direction::Forward), 0);
        assert_eq!(step_index(&matches, 0, Direction::Backward), 1);
    }

    #[test]
    fn highlighting_splits_spans_at_match_boundaries() {
        let line = line("abc");
        let highlighted = apply_highlights(
            &line,
            &[Highlight {
                start: 1,
                end: 2,
                style: TextStyle {
                    bold: true,
                    ..TextStyle::default()
                },
            }],
        );
        assert_eq!(highlighted.spans.len(), 3);
        assert_eq!(highlighted.spans[0].text, "a");
        assert_eq!(highlighted.spans[1].text, "b");
        assert!(highlighted.spans[1].style.bold);
        assert_eq!(highlighted.spans[2].text, "c");
    }

    #[test]
    fn focus_moves_backward_across_blank_lines() {
        let lines = vec![
            line("a"),
            Line::blank(),
            line("b"),
            Line::blank(),
            line("c"),
        ];
        assert_eq!(focus_after_move(&lines, 2, -1), 0);
        assert_eq!(focus_after_move(&lines, 2, 1), 4);
    }

    #[test]
    fn image_height_adapts_to_the_viewport() {
        assert_eq!(viewport_image_rows(30, 24), 13);
        assert_eq!(viewport_image_rows(30, 10), 5);
        assert_eq!(viewport_image_rows(30, 2), 1);
        assert_eq!(viewport_image_rows(4, 24), 4);
    }

    #[test]
    fn refuses_non_web_link_schemes() {
        assert!(open_url("javascript:alert(1)").is_err());
        assert!(open_url("file:///etc/passwd").is_err());
    }
}
