use std::{
    collections::{HashMap, HashSet},
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError},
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
    image::{CELL_HEIGHT, CELL_WIDTH, ImageAsset, ImageMap, PreparedImages, RemoteResult},
    kitty::{self, Registry, SourceRect},
    layout::{self, GraphicCell, LayoutOptions, Line, LineKind},
    render::paint,
    term::TerminalGuard,
    theme::Theme,
};

const SCROLL_POLL: Duration = Duration::from_millis(100);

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
    app.reflow(columns);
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
            if self.drain_remote() {
                self.reflow(self.screen_width);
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

    fn reflow(&mut self, columns: u16) {
        let anchor = self.visible_anchor();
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
                max_image_rows: self.max_image_rows,
                cell_width: self.cell_width,
                cell_height: self.cell_height,
                styled: true,
                theme: self.theme,
            },
        );
        self.lines = rendered.lines;
        if let Some(anchor) = anchor {
            if let Some(index) = self
                .lines
                .iter()
                .position(|line| line.plain_text().starts_with(anchor.as_str()))
            {
                self.scroll = index;
            }
        }
    }

    fn visible_anchor(&self) -> Option<String> {
        self.lines
            .iter()
            .skip(self.scroll)
            .find(|line| !line.is_blank() && !matches!(line.kind, LineKind::Graphic(_)))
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

        for command in self.registry.finish_frame() {
            queue!(stdout, Print(command))?;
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
        let percent = scroll
            .saturating_mul(100)
            .checked_div(max_scroll)
            .unwrap_or(100);
        let mut status = format!(" {}  {}% ", self.name, percent.min(100));
        if !self.pending.is_empty() {
            status.push_str(&format!("{} loading  ", self.pending.len()));
        }
        if self.failed_images > 0 {
            status.push_str(&format!("{} image failed  ", self.failed_images));
        }
        if self.images_enabled && !self.graphics {
            status.push_str("images: text only  ");
        }
        status.push_str("q quit  j/k scroll  ? help ");
        status
    }

    fn max_scroll(&self, content_height: usize) -> usize {
        self.lines.len().saturating_sub(content_height)
    }

    fn handle_key(&mut self, key: KeyEvent, rows: u16) -> bool {
        let content_height = usize::from(rows.saturating_sub(1)).max(1);
        let max_scroll = self.max_scroll(content_height);

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return true;
        }

        if self.help {
            match key.code {
                KeyCode::Char('?') | KeyCode::Esc => self.help = false,
                KeyCode::Char('q') => return true,
                _ => {}
            }
            return false;
        }

        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return true,
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('j') | KeyCode::Down => {
                self.scroll = (self.scroll + 1).min(max_scroll);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.scroll = self.scroll.saturating_sub(1);
            }
            KeyCode::Char('d') => {
                self.scroll = (self.scroll + content_height / 2).min(max_scroll);
            }
            KeyCode::Char('u') => {
                self.scroll = self.scroll.saturating_sub(content_height / 2);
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
    "j / k, arrows   scroll one line",
    "d / u           half page",
    "Space / b       page",
    "g / G           top / bottom",
    "?               close help",
    "q / Esc         quit",
];

fn draw_help(stdout: &mut io::Stdout, screen_width: u16, rows: u16) -> Result<()> {
    let content_height = usize::from(rows.saturating_sub(1));
    let screen_width = usize::from(screen_width);
    let width = screen_width.saturating_sub(4).min(52);
    let height = HELP_LINES.len() + 2;
    if width < 24 || content_height < height {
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
            let line = HELP_LINES[row - 1];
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
    use super::crop_rect;
    use crate::{image::ImageAsset, layout::GraphicCell};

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
}
