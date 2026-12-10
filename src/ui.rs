use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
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
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    queue,
    style::{Attribute, Color, Print, SetAttribute, SetBackgroundColor, SetForegroundColor},
    terminal::{self, Clear, ClearType},
};
use regex::{Regex, RegexBuilder};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    doc::{self, Document},
    image::{
        self, CELL_HEIGHT, CELL_WIDTH, ImageAsset, ImageMap, MermaidMap, MermaidOptions,
        MermaidResult, MermaidState, PreparedImages, RemoteConfig, RemoteResult,
    },
    kitty::{self, Registry, SourceRect},
    layout::{self, GraphicCell, LayoutOptions, Line, LineKind, Span, TextStyle},
    options::SidebarMode,
    render::paint,
    term::TerminalGuard,
    theme::{Rgb, Theme},
    watch::FileWatcher,
};

const SCROLL_POLL: Duration = Duration::from_millis(100);
const PENDING_TIMEOUT: Duration = Duration::from_millis(700);
const HALF_PAGE_MIN: usize = 1;
const FORCED_SIDEBAR_MIN_COLUMNS: u16 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Forward,
    Backward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Rendered,
    Source,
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

/// Inputs needed to open the reader and, when the document is a file, reload it.
pub struct ReaderOptions {
    pub name: String,
    pub text: String,
    pub path: Option<PathBuf>,
    pub base_dir: Option<PathBuf>,
    pub width_cap: u16,
    pub images_enabled: bool,
    pub graphics: bool,
    pub max_image_rows: usize,
    pub text_sizing: bool,
    pub sidebar: SidebarMode,
    pub sidebar_width: u16,
    pub sidebar_min_columns: u16,
    pub watch: bool,
    pub watch_debounce: Duration,
    pub watch_poll: Duration,
    pub remote: RemoteConfig,
    pub mermaid: MermaidOptions,
}

/// Run the full-screen reader.
pub fn run_tui(
    document: Document,
    prepared: PreparedImages,
    options: ReaderOptions,
    theme: &Theme,
) -> Result<()> {
    let _guard = TerminalGuard::enter()?;
    let (columns, rows) = terminal::size().context("failed to read the terminal size")?;
    let (cell_width, cell_height) = cell_metrics();
    let mut app = App::new(document, prepared, options, cell_width, cell_height, theme);
    app.reflow(columns, rows);
    app.run(rows)
}

struct App<'a> {
    document: Document,
    mode: ViewMode,
    text: String,
    source_scroll: usize,
    render_scroll: usize,
    images: ImageMap,
    image_by_id: HashMap<u32, Arc<ImageAsset>>,
    pending: HashSet<String>,
    remote_rx: Option<Receiver<RemoteResult>>,
    mermaid: MermaidMap,
    mermaid_rx: Option<Receiver<MermaidResult>>,
    failed_images: usize,
    theme: &'a Theme,
    name: String,
    path: Option<PathBuf>,
    base_dir: Option<PathBuf>,
    remote: RemoteConfig,
    mermaid_options: MermaidOptions,
    watcher: Option<FileWatcher>,
    last_watch_poll: Instant,
    lines: Vec<Line>,
    scroll: usize,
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
    article_left: usize,
    sidebar_pref: bool,
    sidebar_visible: bool,
    sidebar_focused: bool,
    sidebar_index: usize,
    sidebar_scroll: usize,
    sidebar_left: usize,
    sidebar_mode: SidebarMode,
    sidebar_width: u16,
    sidebar_min_columns: u16,
    watch_debounce: Duration,
    watch_poll: Duration,
    screen_width: u16,
    screen_height: u16,
    images_enabled: bool,
    graphics: bool,
    max_image_rows: usize,
    cell_width: u32,
    cell_height: u32,
    registry: Registry,
    text_sizing: bool,
    help: bool,
    select_mode: bool,
}

impl<'a> App<'a> {
    fn new(
        document: Document,
        prepared: PreparedImages,
        options: ReaderOptions,
        cell_width: u32,
        cell_height: u32,
        theme: &'a Theme,
    ) -> Self {
        let mut app = Self {
            document,
            mode: ViewMode::Rendered,
            text: options.text,
            source_scroll: 0,
            render_scroll: 0,
            images: ImageMap::new(),
            image_by_id: HashMap::new(),
            pending: HashSet::new(),
            remote_rx: None,
            mermaid: MermaidMap::new(),
            mermaid_rx: None,
            failed_images: 0,
            theme,
            name: options.name,
            path: options.path,
            base_dir: options.base_dir,
            remote: options.remote,
            mermaid_options: options.mermaid,
            watcher: None,
            last_watch_poll: Instant::now(),
            lines: Vec::new(),
            scroll: 0,
            key_pending: None,
            pending_since: Instant::now(),
            search: Search::default(),
            toc: Toc::default(),
            links: Vec::new(),
            selected_link: None,
            jump_back: Vec::new(),
            jump_forward: Vec::new(),
            status_message: None,
            width_cap: options.width_cap,
            article_width: usize::from(options.width_cap),
            article_left: 0,
            sidebar_pref: options.sidebar != SidebarMode::Off,
            sidebar_visible: false,
            sidebar_focused: false,
            sidebar_index: 0,
            sidebar_scroll: 0,
            sidebar_left: 0,
            sidebar_mode: options.sidebar,
            sidebar_width: options.sidebar_width,
            sidebar_min_columns: options.sidebar_min_columns,
            watch_debounce: options.watch_debounce,
            watch_poll: options.watch_poll,
            screen_width: 80,
            screen_height: 24,
            images_enabled: options.images_enabled,
            graphics: options.graphics,
            max_image_rows: options.max_image_rows,
            cell_width,
            cell_height,
            registry: Registry::new(),
            text_sizing: options.text_sizing,
            help: false,
            select_mode: false,
        };
        app.apply_prepared(prepared);
        if options.watch {
            app.retarget_watch();
        }
        app
    }

    fn apply_prepared(&mut self, prepared: PreparedImages) {
        let PreparedImages {
            images,
            pending,
            receiver,
            mermaid,
            mermaid_receiver,
        } = prepared;
        self.image_by_id = images
            .values()
            .map(|asset| (asset.id, Arc::clone(asset)))
            .collect();
        self.images = images;
        self.pending = pending;
        self.remote_rx = receiver;
        self.mermaid = mermaid;
        self.mermaid_rx = mermaid_receiver;
        self.failed_images = 0;
    }

    /// Rebuild watcher targets from the current document and image references.
    fn retarget_watch(&mut self) {
        let Some(path) = &self.path else {
            self.watcher = None;
            return;
        };

        let mut targets = BTreeSet::new();
        targets.insert(path.clone());
        for image_path in image::local_image_paths(&self.document, self.base_dir.as_deref()) {
            targets.insert(image_path);
        }
        let targets: Vec<PathBuf> = targets.into_iter().collect();

        match &mut self.watcher {
            Some(watcher) => watcher.retarget(targets),
            None => self.watcher = Some(FileWatcher::new(targets, self.watch_debounce)),
        }
        self.last_watch_poll = Instant::now();
    }

    fn poll_watch(&mut self) -> bool {
        if self.watcher.is_none() || self.last_watch_poll.elapsed() < self.watch_poll {
            return false;
        }
        self.last_watch_poll = Instant::now();
        let changed = self
            .watcher
            .as_mut()
            .is_some_and(|watcher| watcher.poll(Instant::now()));
        if changed {
            self.reload();
        }
        changed
    }

    /// Re-read the file, preserving the visible anchor and dropping stale assets.
    fn reload(&mut self) {
        let Some(path) = self.path.clone() else {
            self.status_message = Some("nothing to reload for stdin".to_string());
            return;
        };

        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                // The watcher already recorded the failed fingerprint, so a
                // repeated failure will not retrigger until the file changes.
                self.status_message = Some(format!("reload failed: {error}"));
                return;
            }
        };

        let document = doc::parse(&text);
        let prepared = image::prepare(
            &document,
            self.base_dir.as_deref(),
            self.graphics,
            &self.remote,
            &self.mermaid_options,
        );

        if self.graphics {
            let mut stdout = io::stdout();
            let _ = stdout.write_all(self.registry.cleanup().as_bytes());
            let _ = stdout.flush();
            self.registry = Registry::new();
        }

        self.document = document;
        self.text = text;
        self.apply_prepared(prepared);
        self.reflow(self.screen_width, self.screen_height);
        self.retarget_watch();
        self.status_message = Some("reloaded".to_string());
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
            if self.drain_mermaid() {
                self.reflow(self.screen_width, rows);
                dirty = true;
            }
            if self.poll_watch() {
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
        if self.mode == ViewMode::Source {
            self.reflow_source(columns, rows);
            return;
        }
        let scroll_anchor = self.visible_anchor();
        self.reflow_with_anchor(columns, rows, scroll_anchor);
    }

    fn reflow_source(&mut self, columns: u16, rows: u16) {
        let scroll_anchor = self.visible_anchor();
        self.screen_width = columns.max(1);
        self.screen_height = rows.max(1);
        let geometry = sidebar_geometry(
            self.screen_width,
            self.width_cap,
            SidebarMode::Off,
            self.sidebar_width,
            self.sidebar_min_columns,
            false,
        );
        self.sidebar_visible = false;
        self.sidebar_focused = false;
        self.sidebar_left = geometry.sidebar_left;
        self.article_left = geometry.article_left;
        self.article_width = geometry.article_width;
        self.build_source_lines();
        if let Some(anchor) = scroll_anchor {
            if let Some(index) = self.find_line(&anchor) {
                self.scroll = index;
            }
        }
        let content_height = usize::from(rows.saturating_sub(1)).max(1);
        self.scroll = self.scroll.min(self.max_scroll(content_height));
        self.refresh_search();
        self.jump_back.clear();
        self.jump_forward.clear();
    }

    fn build_source_lines(&mut self) {
        self.lines = layout::source_lines(&self.text, self.article_width, self.theme);
    }

    fn enter_source(&mut self) {
        self.render_scroll = self.scroll;
        self.mode = ViewMode::Source;
        self.sidebar_focused = false;
        self.sidebar_visible = false;
        self.toc.open = false;
        self.help = false;
        self.selected_link = None;
        self.links.clear();
        self.clear_search();
        self.jump_back.clear();
        self.jump_forward.clear();
        self.build_source_lines();
        let content_height = usize::from(self.screen_height.saturating_sub(1)).max(1);
        self.scroll = self.source_scroll.min(self.max_scroll(content_height));
        self.status_message = None;
    }

    fn leave_source(&mut self) {
        self.source_scroll = self.scroll;
        self.mode = ViewMode::Rendered;
        self.clear_search();
        self.selected_link = None;
        self.reflow_with_anchor(self.screen_width, self.screen_height, None);
        let content_height = usize::from(self.screen_height.saturating_sub(1)).max(1);
        self.scroll = self.render_scroll.min(self.max_scroll(content_height));
        self.status_message = None;
    }

    fn toggle_source(&mut self) {
        match self.mode {
            ViewMode::Rendered => self.enter_source(),
            ViewMode::Source => self.leave_source(),
        }
    }

    fn enter_select(&mut self) {
        self.select_mode = true;
        self.status_message = None;
        let _ = crossterm::execute!(io::stdout(), DisableMouseCapture);
    }

    fn leave_select(&mut self) {
        self.select_mode = false;
        self.status_message = None;
        let _ = crossterm::execute!(io::stdout(), EnableMouseCapture);
    }

    fn toggle_select(&mut self) {
        if self.select_mode {
            self.leave_select();
        } else {
            self.enter_select();
        }
    }

    fn reflow_with_anchor(&mut self, columns: u16, rows: u16, scroll_anchor: Option<String>) {
        let (cell_width, cell_height) = cell_metrics();
        self.cell_width = cell_width;
        self.cell_height = cell_height;
        self.screen_width = columns.max(1);
        self.screen_height = rows.max(1);
        let geometry = sidebar_geometry(
            self.screen_width,
            self.width_cap,
            self.sidebar_mode,
            self.sidebar_width,
            self.sidebar_min_columns,
            self.sidebar_pref,
        );
        self.sidebar_visible = geometry.visible;
        self.sidebar_left = geometry.sidebar_left;
        self.article_left = geometry.article_left;
        self.article_width = geometry.article_width;
        if !geometry.visible {
            self.sidebar_focused = false;
        }
        let width = geometry.article_width;
        let rendered = layout::layout(
            &self.document,
            &LayoutOptions {
                width,
                text_sizing: self.text_sizing,
                images_enabled: self.images_enabled,
                graphics: self.graphics,
                images: Some(&self.images),
                pending: Some(&self.pending),
                mermaid: Some(&self.mermaid),
                max_image_rows: viewport_image_rows(self.max_image_rows, rows),
                cell_width: self.cell_width,
                cell_height: self.cell_height,
                styled: true,
                theme: self.theme,
            },
        );
        self.lines = rendered.lines;
        if let Some(anchor) = scroll_anchor {
            if let Some(index) = self.find_line(&anchor) {
                self.scroll = index;
            }
        }
        self.rebuild_toc();
        self.rebuild_links();
        self.refresh_search();
        self.jump_back.clear();
        self.jump_forward.clear();
    }

    fn find_line(&self, anchor: &str) -> Option<usize> {
        // Reflow can move the anchor when wrapping changes. Prefer the match
        // closest to the previous scroll position so duplicate lines above the
        // viewport cannot pull the reader backwards.
        self.lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.plain_text().starts_with(anchor))
            .min_by_key(|(index, _)| index.abs_diff(self.scroll))
            .map(|(index, _)| index)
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

    fn drain_mermaid(&mut self) -> bool {
        let mut results = Vec::new();
        let mut disconnected = false;
        if let Some(receiver) = &self.mermaid_rx {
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
            self.mermaid_rx = None;
        }

        let changed = !results.is_empty();
        for result in results {
            self.apply_mermaid(result);
        }
        changed
    }

    fn apply_mermaid(&mut self, result: MermaidResult) {
        match result.result {
            Ok(asset) => {
                let id = asset.id;
                let key = asset.source.clone();
                let asset = Arc::new(asset);
                self.images.insert(key.clone(), Arc::clone(&asset));
                self.image_by_id.insert(id, asset);
                self.mermaid.insert(key, MermaidState::Ready);
            }
            Err(error) => {
                self.mermaid.insert(result.key, MermaidState::Failed(error));
            }
        }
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

    fn scroll_view(&mut self, delta: isize, content_height: usize) {
        let max_scroll = self.max_scroll(content_height);
        let target = if delta >= 0 {
            self.scroll.saturating_add(delta as usize)
        } else {
            self.scroll.saturating_sub((-delta) as usize)
        };
        self.scroll = target.min(max_scroll);
    }

    fn scroll_target(&self, line: usize, content_height: usize, center: bool) -> usize {
        let max_scroll = self.max_scroll(content_height);
        if center {
            line.saturating_sub(content_height / 2).min(max_scroll)
        } else {
            line.min(max_scroll)
        }
    }

    fn next_paragraph_target(&self, content_height: usize) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let mut index = self.scroll.saturating_add(1);
        while index < self.lines.len() && !self.lines[index].is_blank() {
            index += 1;
        }
        while index < self.lines.len()
            && (self.lines[index].is_blank()
                || matches!(
                    self.lines[index].kind,
                    LineKind::Graphic(_) | LineKind::Placeholder
                ))
        {
            index += 1;
        }
        self.scroll_target(
            index.min(self.lines.len().saturating_sub(1)),
            content_height,
            false,
        )
    }

    fn previous_paragraph_target(&self, content_height: usize) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let mut index = self.scroll;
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
        self.scroll_target(index, content_height, false)
    }

    fn next_heading_target(&self, content_height: usize) -> Option<usize> {
        self.lines
            .iter()
            .enumerate()
            .skip(self.scroll.saturating_add(1))
            .find(|(_, line)| matches!(line.kind, LineKind::Heading(_)))
            .map(|(index, _)| self.scroll_target(index, content_height, false))
    }

    fn previous_heading_target(&self, content_height: usize) -> Option<usize> {
        (0..self.scroll)
            .rev()
            .find(|&index| matches!(self.lines[index].kind, LineKind::Heading(_)))
            .map(|index| self.scroll_target(index, content_height, false))
    }

    fn push_jump_location(&mut self, location: usize) {
        if location != self.scroll {
            self.jump_back.push(location);
            self.jump_forward.clear();
        }
    }

    fn record_jump(&mut self, target: usize) {
        if target == self.scroll {
            return;
        }
        self.push_jump_location(self.scroll);
        self.scroll = target;
    }

    fn jump_back(&mut self, content_height: usize) {
        if let Some(target) = self.jump_back.pop() {
            self.jump_forward.push(self.scroll);
            self.scroll = target.min(self.max_scroll(content_height));
        }
    }

    fn jump_forward(&mut self, content_height: usize) {
        if let Some(target) = self.jump_forward.pop() {
            self.jump_back.push(self.scroll);
            self.scroll = target.min(self.max_scroll(content_height));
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
        let current_line = self.scroll;
        self.toc.entries = entries;
        self.toc.index = self
            .toc
            .entries
            .iter()
            .position(|entry| entry.line >= current_line)
            .unwrap_or_else(|| self.toc.entries.len().saturating_sub(1));
        if self.toc.entries.is_empty() {
            self.toc.open = false;
            self.sidebar_index = 0;
            self.sidebar_scroll = 0;
        } else {
            if !self.sidebar_focused {
                self.sidebar_index = self.toc.index;
            }
            self.sidebar_index = self.sidebar_index.min(self.toc.entries.len() - 1);
            self.sidebar_scroll = self
                .sidebar_scroll
                .min(self.toc.entries.len().saturating_sub(1));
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
        self.search.saved_scroll = self.scroll;
        self.scroll = self.scroll.min(self.max_scroll(content_height));
    }

    fn update_search(&mut self, content_height: usize) {
        if self.search.query.is_empty() {
            self.search.matcher = None;
            self.search.matches.clear();
            self.search.current = None;
            self.search.highlight = false;
            self.scroll = self
                .search
                .saved_scroll
                .min(self.max_scroll(content_height));
            return;
        }

        let direction = self.search.direction.unwrap_or(Direction::Forward);
        self.search.matcher = build_matcher(&self.search.query);
        self.refresh_search();
        if self.search.matches.is_empty() {
            self.scroll = self
                .search
                .saved_scroll
                .min(self.max_scroll(content_height));
            return;
        }
        self.search.highlight = true;
        let index = choose_match(&self.search.matches, self.search.saved_scroll, direction);
        self.search_jump(index, content_height, false);
    }

    fn search_jump(&mut self, index: usize, content_height: usize, record: bool) {
        let Some(match_ref) = self.search.matches.get(index).copied() else {
            return;
        };
        let target = self.scroll_target(match_ref.line, content_height, true);
        if record {
            self.record_jump(target);
        } else {
            self.scroll = target;
        }
        self.search.current = Some(index);
    }

    fn search_step(&mut self, direction: Direction, content_height: usize) {
        if self.search.matches.is_empty() {
            return;
        }
        let next = match self.search.current {
            Some(current) => step_index(&self.search.matches, current, direction),
            None => choose_match(&self.search.matches, self.scroll, direction),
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
        self.scroll = self
            .search
            .saved_scroll
            .min(self.max_scroll(content_height));
    }

    fn accept_search(&mut self) {
        self.search.active = false;
        self.search.highlight = !self.search.matches.is_empty();
        if self.scroll != self.search.saved_scroll {
            self.push_jump_location(self.search.saved_scroll);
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

    fn open_toc(&mut self) {
        if self.toc.entries.is_empty() {
            return;
        }
        self.toc.open = true;
        self.toc.index = self
            .toc
            .entries
            .iter()
            .position(|entry| entry.line >= self.scroll)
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
            let target = self.scroll_target(entry.line, content_height, false);
            self.record_jump(target);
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
        self.scroll = self.scroll_target(link.line, content_height, true);
        self.status_message = Some(link.url);
    }

    fn selected_link_url(&self) -> Option<&str> {
        if let Some(link) = self.selected_link.and_then(|index| self.links.get(index)) {
            return Some(link.url.as_str());
        }
        self.links
            .iter()
            .find(|link| link.line == self.scroll)
            .map(|link| link.url.as_str())
    }

    fn open_link(&mut self) -> Result<()> {
        let Some(url) = self.selected_link_url().map(ToString::to_string) else {
            self.status_message = Some("no link on the top visible line".to_string());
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
        let left = self.article_left;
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

        if self.sidebar_visible {
            self.draw_sidebar(&mut stdout, rows)?;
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

    fn current_heading_index(&self) -> usize {
        self.toc
            .entries
            .iter()
            .rposition(|entry| entry.line <= self.scroll)
            .unwrap_or(0)
    }

    /// Visible range of sidebar entries and the scroll offset used to draw it.
    fn sidebar_view(&mut self, content_height: usize) -> (usize, usize) {
        let entries = self.toc.entries.len();
        if entries == 0 || content_height <= 1 {
            self.sidebar_scroll = 0;
            return (0, 0);
        }

        let visible = (content_height - 1).min(entries);
        let anchor = if self.sidebar_focused {
            self.sidebar_index
        } else {
            self.current_heading_index()
        };
        let start = anchor
            .saturating_sub(visible / 2)
            .min(entries.saturating_sub(visible));
        self.sidebar_scroll = start;
        (start, visible)
    }

    fn draw_sidebar(&mut self, stdout: &mut io::Stdout, rows: u16) -> Result<()> {
        let content_height = usize::from(rows.saturating_sub(1));
        if content_height == 0 || self.sidebar_left == 0 {
            return Ok(());
        }

        let left = self.sidebar_left;
        let separator = left.saturating_sub(1);
        let inner = usize::from(self.screen_width)
            .saturating_sub(left)
            .saturating_sub(1)
            .max(1);
        let theme = self.theme;

        for row in 0..content_height {
            queue!(
                stdout,
                MoveTo(
                    u16::try_from(separator).unwrap_or(u16::MAX),
                    u16::try_from(row).unwrap_or(u16::MAX)
                ),
                SetForegroundColor(color(theme.border)),
                Print("│"),
                SetAttribute(Attribute::Reset)
            )?;
        }

        queue!(
            stdout,
            MoveTo(u16::try_from(left).unwrap_or(u16::MAX), 0),
            SetForegroundColor(color(theme.headings[0])),
            SetAttribute(Attribute::Bold),
            Print(truncate_to_width("Contents", inner)),
            SetAttribute(Attribute::Reset)
        )?;

        if self.toc.entries.is_empty() {
            queue!(
                stdout,
                MoveTo(u16::try_from(left).unwrap_or(u16::MAX), 1),
                SetForegroundColor(color(theme.muted)),
                Print(truncate_to_width("No headings", inner)),
                SetAttribute(Attribute::Reset)
            )?;
            return Ok(());
        }

        let count = self.toc.entries.len().to_string();
        let count_width = UnicodeWidthStr::width(count.as_str());
        if count_width + 2 < inner {
            queue!(
                stdout,
                MoveTo(
                    u16::try_from(left + inner - count_width).unwrap_or(u16::MAX),
                    0
                ),
                SetForegroundColor(color(theme.muted)),
                Print(count),
                SetAttribute(Attribute::Reset)
            )?;
        }

        let (start, visible) = self.sidebar_view(content_height);
        let current = self.current_heading_index();
        for offset in 0..visible {
            let index = start + offset;
            let Some(entry) = self.toc.entries.get(index) else {
                break;
            };
            let row = 1 + offset;
            let indent = usize::from(entry.level.saturating_sub(1)) * 2;
            let indent = indent.min(inner.saturating_sub(4));
            let marker = if index == current { "▸ " } else { "  " };
            let text = format!("{}{}{}", " ".repeat(indent), marker, entry.title);
            let text = truncate_to_width(&text, inner);
            let padding = inner.saturating_sub(UnicodeWidthStr::width(text.as_str()));
            let selected = self.sidebar_focused && index == self.sidebar_index;

            queue!(
                stdout,
                MoveTo(
                    u16::try_from(left).unwrap_or(u16::MAX),
                    u16::try_from(row).unwrap_or(u16::MAX)
                )
            )?;
            if selected {
                queue!(
                    stdout,
                    SetForegroundColor(color(theme.search_fg)),
                    SetBackgroundColor(color(theme.link)),
                    SetAttribute(Attribute::Bold)
                )?;
            } else if index == current {
                queue!(
                    stdout,
                    SetForegroundColor(color(theme.link)),
                    SetAttribute(Attribute::Bold)
                )?;
            } else {
                queue!(stdout, SetForegroundColor(color(theme.body)))?;
            }
            queue!(
                stdout,
                Print(format!("{text}{}", " ".repeat(padding))),
                SetAttribute(Attribute::Reset)
            )?;
        }
        Ok(())
    }

    fn focus_sidebar(&mut self) {
        if self.mode != ViewMode::Rendered || !self.sidebar_visible {
            return;
        }
        self.sidebar_focused = true;
        self.sidebar_index = self.current_heading_index();
        self.status_message = None;
    }

    fn toggle_sidebar(&mut self) {
        if self.mode == ViewMode::Source {
            self.status_message = Some("outline unavailable in source mode".to_string());
            return;
        }
        if self.sidebar_mode == SidebarMode::Off
            || (self.sidebar_mode == SidebarMode::Auto
                && self.screen_width < self.sidebar_min_columns)
            || (self.sidebar_mode == SidebarMode::On
                && self.screen_width < FORCED_SIDEBAR_MIN_COLUMNS)
        {
            self.open_toc();
            return;
        }
        self.sidebar_pref = !self.sidebar_pref;
        self.sidebar_focused = false;
        self.reflow(self.screen_width, self.screen_height);
        if self.sidebar_visible {
            self.focus_sidebar();
        }
    }

    fn sidebar_move(&mut self, delta: isize) {
        if self.toc.entries.is_empty() {
            return;
        }
        let last = self.toc.entries.len().saturating_sub(1);
        let next = (self.sidebar_index as isize + delta).clamp(0, last as isize);
        self.sidebar_index = next as usize;
    }

    fn sidebar_accept(&mut self, content_height: usize) {
        if let Some(entry) = self.toc.entries.get(self.sidebar_index).cloned() {
            let target = self.scroll_target(entry.line, content_height, false);
            self.record_jump(target);
        }
        self.sidebar_focused = false;
    }

    fn handle_sidebar_key(&mut self, key: KeyEvent, content_height: usize) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => self.sidebar_move(5),
                KeyCode::Char('u') => self.sidebar_move(-5),
                KeyCode::Char('h') | KeyCode::Char('H') => self.sidebar_focused = false,
                KeyCode::Char('l') | KeyCode::Char('L') => {}
                _ => return false,
            }
            return true;
        }

        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.sidebar_move(1),
            KeyCode::Char('k') | KeyCode::Up => self.sidebar_move(-1),
            KeyCode::PageDown => self.sidebar_move(10),
            KeyCode::PageUp => self.sidebar_move(-10),
            KeyCode::Char('G') | KeyCode::End => {
                self.sidebar_index = self.toc.entries.len().saturating_sub(1);
            }
            KeyCode::Home => self.sidebar_index = 0,
            KeyCode::Char('g') => {
                self.key_pending = Some(Pending::G);
                self.pending_since = Instant::now();
            }
            KeyCode::Enter => self.sidebar_accept(content_height),
            KeyCode::Char('t') => self.toggle_sidebar(),
            KeyCode::Esc | KeyCode::Backspace => self.sidebar_focused = false,
            KeyCode::Char('/') => {
                self.sidebar_focused = false;
                self.open_search(Direction::Forward, content_height);
            }
            KeyCode::Char('?') => {
                self.sidebar_focused = false;
                self.open_search(Direction::Backward, content_height);
            }
            _ => return false,
        }
        true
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

        if self.select_mode {
            return " select  drag to copy  Esc return ".to_string();
        }

        if self.sidebar_focused {
            return " contents  j/k move  Enter jump  Ctrl-h doc ".to_string();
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
            self.scroll.saturating_add(1),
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
        let mermaid_pending = self
            .mermaid
            .values()
            .filter(|state| matches!(state, MermaidState::Pending))
            .count();
        if mermaid_pending > 0 {
            status.push_str(&format!("{mermaid_pending} diagram rendering  "));
        }
        if self.images_enabled && !self.graphics {
            status.push_str("images: text only  ");
        }
        if self.mode == ViewMode::Source {
            status.push_str("source  s rendered  ");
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

        if self.select_mode && matches!(key.code, KeyCode::Esc | KeyCode::Char('v')) {
            self.leave_select();
            return false;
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

        if self.sidebar_focused && self.handle_sidebar_key(key, content_height) {
            return false;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => {
                    let step = (content_height / 2).max(HALF_PAGE_MIN);
                    self.scroll_view(step as isize, content_height);
                }
                KeyCode::Char('u') => {
                    let step = (content_height / 2).max(HALF_PAGE_MIN);
                    self.scroll_view(-(step as isize), content_height);
                }
                KeyCode::Char('f') => {
                    self.scroll_view(content_height as isize, content_height);
                }
                KeyCode::Char('b') => {
                    self.scroll_view(-(content_height as isize), content_height);
                }
                KeyCode::Char('e') => self.scroll_view(1, content_height),
                KeyCode::Char('y') => self.scroll_view(-1, content_height),
                KeyCode::Char('o') => self.jump_back(content_height),
                KeyCode::Char('i') => self.jump_forward(content_height),
                KeyCode::Char('h') | KeyCode::Char('H') => self.sidebar_focused = false,
                KeyCode::Char('l') | KeyCode::Char('L') => {
                    if self.mode == ViewMode::Source {
                        self.status_message =
                            Some("outline unavailable in source mode".to_string());
                    } else if self.sidebar_visible {
                        self.focus_sidebar();
                    } else {
                        self.open_toc();
                    }
                }
                _ => {}
            }
            return false;
        }

        self.status_message = None;

        match key.code {
            KeyCode::Char('q') => return true,
            KeyCode::Char('r') => self.reload(),
            KeyCode::Char('s') => self.toggle_source(),
            KeyCode::Char('v') => self.toggle_select(),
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
                // Reserved for a future View/Select mode. Swallow the next key so
                // muscle-memory `zt`/`zz`/`zb` cannot trigger another command.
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
            KeyCode::Char('j') | KeyCode::Down => self.scroll_view(1, content_height),
            KeyCode::Char('k') | KeyCode::Up => self.scroll_view(-1, content_height),
            KeyCode::PageDown | KeyCode::Char(' ') => {
                self.scroll_view(content_height as isize, content_height);
            }
            KeyCode::PageUp => {
                self.scroll_view(-(content_height as isize), content_height);
            }
            KeyCode::Char('G') | KeyCode::End => {
                let target = self.max_scroll(content_height);
                self.record_jump(target);
            }
            KeyCode::Home => self.record_jump(0),
            KeyCode::Char('H') => self.record_jump(0),
            KeyCode::Char('M') => {
                let target = self.max_scroll(content_height) / 2;
                self.record_jump(target);
            }
            KeyCode::Char('L') => {
                let target = self.max_scroll(content_height);
                self.record_jump(target);
            }
            KeyCode::Char('{') => {
                let target = self.previous_paragraph_target(content_height);
                self.record_jump(target);
            }
            KeyCode::Char('}') => {
                let target = self.next_paragraph_target(content_height);
                self.record_jump(target);
            }
            KeyCode::Char('t') => self.toggle_sidebar(),
            KeyCode::Tab => self.cycle_link(Direction::Forward, content_height),
            KeyCode::BackTab => self.cycle_link(Direction::Backward, content_height),
            KeyCode::Enter | KeyCode::Char('o') => {
                if let Err(error) = self.open_link() {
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
            (Pending::Z, _) => true,
            (Pending::G, KeyCode::Char('g')) => {
                if self.sidebar_focused {
                    self.sidebar_index = 0;
                } else {
                    self.record_jump(0);
                }
                true
            }
            (Pending::G, KeyCode::Char('?')) => {
                self.help = true;
                true
            }
            (Pending::G, KeyCode::Char('x')) => {
                if let Err(error) = self.open_link() {
                    self.status_message = Some(format!("open failed: {error:#}"));
                }
                true
            }
            (Pending::NextBracket, KeyCode::Char('h')) => {
                if let Some(target) = self.next_heading_target(content_height) {
                    self.record_jump(target);
                }
                true
            }
            (Pending::PrevBracket, KeyCode::Char('h')) => {
                if let Some(target) = self.previous_heading_target(content_height) {
                    self.record_jump(target);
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

    fn handle_mouse(&mut self, mouse: MouseEvent, rows: u16) -> bool {
        let content_height = usize::from(rows.saturating_sub(1)).max(1);
        let over_sidebar = self.sidebar_visible && usize::from(mouse.column) >= self.sidebar_left;

        match mouse.kind {
            MouseEventKind::ScrollDown => {
                if over_sidebar {
                    self.sidebar_focused = true;
                    self.sidebar_move(3);
                } else {
                    self.scroll_view(1, content_height);
                }
                true
            }
            MouseEventKind::ScrollUp => {
                if over_sidebar {
                    self.sidebar_focused = true;
                    self.sidebar_move(-3);
                } else {
                    self.scroll_view(-1, content_height);
                }
                true
            }
            MouseEventKind::Down(MouseButton::Left) if mouse.row < rows.saturating_sub(1) => {
                if over_sidebar {
                    let (start, visible) = self.sidebar_view(content_height);
                    let row = usize::from(mouse.row);
                    if row >= 1 {
                        let index = start + (row - 1);
                        if index < start + visible && index < self.toc.entries.len() {
                            self.sidebar_index = index;
                            self.sidebar_accept(content_height);
                        }
                    }
                    return true;
                }

                let target = self
                    .scroll
                    .saturating_add(usize::from(mouse.row))
                    .min(self.lines.len().saturating_sub(1));
                if let Some(index) = self.links.iter().position(|link| link.line == target) {
                    self.selected_link = Some(index);
                    if let Err(error) = self.open_link() {
                        self.status_message = Some(format!("open failed: {error:#}"));
                    }
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SidebarGeometry {
    visible: bool,
    article_width: usize,
    article_left: usize,
    sidebar_left: usize,
}

fn sidebar_geometry(
    columns: u16,
    width_cap: u16,
    mode: SidebarMode,
    sidebar_width: u16,
    min_columns: u16,
    prefer_sidebar: bool,
) -> SidebarGeometry {
    let columns = usize::from(columns.max(1));
    let visible = prefer_sidebar
        && mode != SidebarMode::Off
        && match mode {
            SidebarMode::On => columns >= usize::from(FORCED_SIDEBAR_MIN_COLUMNS),
            SidebarMode::Auto | SidebarMode::Off => columns >= usize::from(min_columns),
        };

    if !visible {
        let available = columns.saturating_sub(2).max(10);
        let width = available.min(usize::from(width_cap)).max(10);
        return SidebarGeometry {
            visible,
            article_width: width,
            article_left: columns.saturating_sub(width) / 2,
            sidebar_left: 0,
        };
    }

    let max_sidebar = (columns / 2).max(8);
    let sidebar_width = usize::from(sidebar_width).clamp(8, max_sidebar);
    let sidebar_left = columns.saturating_sub(sidebar_width);
    let article_area = sidebar_left.saturating_sub(1).max(10);
    let available = article_area.saturating_sub(2).max(10);
    let width = available.min(usize::from(width_cap)).max(10);
    SidebarGeometry {
        visible,
        article_width: width,
        article_left: article_area.saturating_sub(width) / 2,
        sidebar_left,
    }
}

fn color(rgb: Rgb) -> Color {
    Color::Rgb {
        r: rgb.r,
        g: rgb.g,
        b: rgb.b,
    }
}

fn viewport_image_rows(config_max: usize, rows: u16) -> usize {
    let content_height = usize::from(rows.saturating_sub(1)).max(1);
    let viewport_cap = (content_height * 3 / 5).max(1);
    config_max.min(viewport_cap).max(1)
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

fn choose_match(matches: &[Match], anchor: usize, direction: Direction) -> usize {
    match direction {
        Direction::Forward => matches
            .iter()
            .position(|match_ref| match_ref.line >= anchor)
            .unwrap_or(0),
        Direction::Backward => matches
            .iter()
            .rposition(|match_ref| match_ref.line <= anchor)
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
    "mdr — read mode help",
    "",
    "j / k, arrows    scroll one line",
    "Ctrl-d / Ctrl-u  half page",
    "Ctrl-f / Ctrl-b  page",
    "Ctrl-e / Ctrl-y  scroll one line",
    "gg / G           top / bottom",
    "H / M / L        document top/middle/bottom",
    "{ / }            previous / next paragraph",
    "]h / [h          next / previous heading",
    "/ / ?            search forward / backward",
    "n / N            next / previous match",
    "Tab / Shift-Tab  cycle links",
    "Enter / o / gx   open link",
    "Ctrl-o / Ctrl-i  jump back / forward",
    "Ctrl-l / Ctrl-h  sidebar / document",
    "t                contents sidebar / TOC",
    "s                source / rendered",
    "v                select / copy mode",
    "r                reload file",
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
        compute_matches, crop_rect, open_url, sidebar_geometry, step_index, viewport_image_rows,
    };
    use crate::{
        image::ImageAsset,
        layout::{GraphicCell, Line, LineKind, Span, TextStyle},
        options::SidebarMode,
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
    fn sidebar_hides_below_the_threshold() {
        let geometry = sidebar_geometry(80, 100, SidebarMode::Auto, 28, 100, true);
        assert!(!geometry.visible);
        assert_eq!(geometry.sidebar_left, 0);
        assert_eq!(geometry.article_width, 78);
    }

    #[test]
    fn sidebar_reserves_the_right_column() {
        let geometry = sidebar_geometry(120, 100, SidebarMode::Auto, 28, 100, true);
        assert!(geometry.visible);
        assert_eq!(geometry.sidebar_left, 120 - 28);
        assert_eq!(geometry.article_left, 1);
        assert_eq!(geometry.article_width, 89);
    }

    #[test]
    fn preference_can_hide_a_wide_sidebar() {
        let geometry = sidebar_geometry(100, 100, SidebarMode::Auto, 28, 100, false);
        assert!(!geometry.visible);
    }

    #[test]
    fn sidebar_modes_control_visibility() {
        let off = sidebar_geometry(120, 100, SidebarMode::Off, 28, 100, true);
        assert!(!off.visible);

        let on_narrow = sidebar_geometry(60, 100, SidebarMode::On, 28, 100, true);
        assert!(on_narrow.visible);

        let on_tiny = sidebar_geometry(40, 100, SidebarMode::On, 28, 100, true);
        assert!(!on_tiny.visible);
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
