//! Line layout: document IR to styled lines.

mod highlight;

use std::{
    collections::{HashMap, HashSet},
    mem, thread,
};

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    doc::model::{Block, CalloutKind, Document, Inline, ListItem, TableAlign, plain_text},
    image::{
        self, ImageAsset, ImageMap,
        mermaid::{MermaidMap, MermaidState},
    },
    theme::{Rgb, Theme},
};

use highlight::Highlighter;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextStyle {
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub dim: bool,
    pub strike: bool,
}

impl TextStyle {
    #[must_use]
    pub fn with_fg(mut self, color: Rgb) -> Self {
        self.fg = Some(color);
        self
    }

    #[must_use]
    pub fn with_bg(mut self, color: Rgb) -> Self {
        self.bg = Some(color);
        self
    }

    #[must_use]
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    #[must_use]
    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: TextStyle,
    pub link: Option<String>,
}

impl Span {
    #[must_use]
    pub fn new(text: impl Into<String>, style: TextStyle) -> Self {
        Self {
            text: text.into(),
            style,
            link: None,
        }
    }

    #[must_use]
    pub fn width(&self) -> usize {
        UnicodeWidthStr::width(self.text.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Normal,
    Heading(u8),
    Code,
    Table,
    Rule,
    Graphic(GraphicCell),
    Placeholder,
}

/// A reserved row of a graphics placement.
///
/// Every row of the image gets its own `Line`, which keeps line indices and
/// terminal rows one-to-one. `row_offset` lets the painter crop the top when the
/// user scrolls into the middle of an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicCell {
    pub image_id: u32,
    pub placement_id: u32,
    pub columns: u16,
    pub rows: u16,
    pub row_offset: u16,
    pub left: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub spans: Vec<Span>,
    pub kind: LineKind,
    pub scale: u8,
}

impl Line {
    #[must_use]
    pub fn new(spans: Vec<Span>, kind: LineKind, scale: u8) -> Self {
        Self { spans, kind, scale }
    }

    #[must_use]
    pub fn blank() -> Self {
        Self {
            spans: Vec::new(),
            kind: LineKind::Normal,
            scale: 1,
        }
    }

    #[must_use]
    pub fn plain_text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }

    #[must_use]
    pub fn width(&self) -> usize {
        self.spans.iter().map(Span::width).sum()
    }

    #[must_use]
    pub fn is_blank(&self) -> bool {
        !matches!(self.kind, LineKind::Graphic(_))
            && self.spans.iter().all(|span| span.text.trim().is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderDoc {
    pub lines: Vec<Line>,
}

pub struct LayoutOptions<'a> {
    pub width: usize,
    pub text_sizing: bool,
    pub images_enabled: bool,
    pub graphics: bool,
    pub images: Option<&'a ImageMap>,
    pub pending: Option<&'a HashSet<String>>,
    pub mermaid: Option<&'a MermaidMap>,
    pub max_image_rows: usize,
    pub cell_width: u32,
    pub cell_height: u32,
    pub styled: bool,
    pub theme: &'a Theme,
}

#[must_use]
pub fn layout(document: &Document, options: &LayoutOptions<'_>) -> RenderDoc {
    let mut layout = Layout::new(options);
    layout.prehighlighted = highlight_code_blocks(&document.blocks, options);
    layout.blocks(&document.blocks, 0);
    while layout.out.last().is_some_and(Line::is_blank) {
        layout.out.pop();
    }
    RenderDoc { lines: layout.out }
}

/// Small documents are cheaper to highlight inline than to spread across threads.
/// Render raw Markdown source as plain, soft-wrapped lines.
///
/// Tabs expand to spaces, control characters are dropped, and long lines wrap at
/// `width`. No borders, line numbers, or syntax highlighting are added so copied
/// text stays clean.
#[must_use]
pub fn source_lines(text: &str, width: usize, theme: &Theme) -> Vec<Line> {
    let width = width.max(10);
    let style = TextStyle {
        fg: Some(theme.body),
        ..TextStyle::default()
    };
    let mut lines = Vec::new();
    let source: Vec<&str> = if text.is_empty() {
        vec![""]
    } else {
        text.lines().collect()
    };

    for line in source {
        let line = sanitize(line);
        if line.is_empty() {
            lines.push(Line::blank());
        } else {
            for wrapped in wrap_spans(vec![Span::new(line, style)], width, width, false) {
                lines.push(Line::new(wrapped, LineKind::Normal, 1));
            }
        }
    }

    while lines.last().is_some_and(Line::is_blank) {
        lines.pop();
    }
    lines
}

const PARALLEL_MIN_BLOCKS: usize = 8;

/// Highlight code on all cores when a document has many fenced blocks.
///
/// Syntax highlighting dominates layout time on code-heavy documents. Blocks
/// are independent, so a scoped thread pool keeps first paint inside the
/// startup budget; small documents stay on the single-threaded path.
fn highlight_code_blocks(
    blocks: &[Block],
    options: &LayoutOptions<'_>,
) -> HashMap<usize, Vec<Line>> {
    let mut jobs = Vec::new();
    collect_code_jobs(blocks, &mut jobs);
    if jobs.len() < PARALLEL_MIN_BLOCKS {
        return HashMap::new();
    }

    let workers = thread::available_parallelism()
        .map(|workers| workers.get())
        .unwrap_or(1)
        .min(jobs.len());
    if workers < 2 {
        return HashMap::new();
    }

    highlight_jobs(&jobs, options, workers)
}

fn highlight_jobs(
    jobs: &[(usize, Option<&str>, &str)],
    options: &LayoutOptions<'_>,
    workers: usize,
) -> HashMap<usize, Vec<Line>> {
    let workers = workers.min(jobs.len()).max(1);
    let highlighter = Highlighter::new(options.theme);
    let width = options.width.max(10);

    if workers == 1 {
        return jobs
            .iter()
            .map(|(key, language, code)| {
                (
                    *key,
                    code_lines(&highlighter, options.theme, width, *language, code),
                )
            })
            .collect();
    }

    let chunk_size = jobs.len().div_ceil(workers);
    let highlighted: Vec<(usize, Vec<Line>)> = thread::scope(|scope| {
        let mut handles = Vec::new();
        for chunk in jobs.chunks(chunk_size) {
            let highlighter = &highlighter;
            let theme = options.theme;
            handles.push(scope.spawn(move || {
                chunk
                    .iter()
                    .map(|(key, language, code)| {
                        (*key, code_lines(highlighter, theme, width, *language, code))
                    })
                    .collect::<Vec<_>>()
            }));
        }
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap_or_default())
            .collect()
    });

    highlighted.into_iter().collect()
}

fn collect_code_jobs<'a>(blocks: &'a [Block], out: &mut Vec<(usize, Option<&'a str>, &'a str)>) {
    for block in blocks {
        match block {
            Block::Code { language, code } => out.push((
                block as *const Block as usize,
                language.as_deref(),
                code.as_str(),
            )),
            Block::Quote { blocks } | Block::Callout { blocks, .. } => {
                collect_code_jobs(blocks, out);
            }
            Block::FootnoteDefinition { blocks, .. } => collect_code_jobs(blocks, out),
            Block::List { items, .. } => {
                for item in items {
                    collect_code_jobs(&item.blocks, out);
                }
            }
            _ => {}
        }
    }
}

struct Layout<'a> {
    options: &'a LayoutOptions<'a>,
    width: usize,
    out: Vec<Line>,
    highlighter: Highlighter,
    prehighlighted: HashMap<usize, Vec<Line>>,
    next_placement: u32,
}

impl<'a> Layout<'a> {
    fn new(options: &'a LayoutOptions<'a>) -> Self {
        Self {
            options,
            width: options.width.max(10),
            out: Vec::new(),
            highlighter: Highlighter::new(options.theme),
            prehighlighted: HashMap::new(),
            next_placement: 1,
        }
    }

    fn base_style(&self) -> TextStyle {
        TextStyle {
            fg: Some(self.options.theme.body),
            ..TextStyle::default()
        }
    }

    fn muted_style(&self) -> TextStyle {
        TextStyle {
            fg: Some(self.options.theme.muted),
            ..TextStyle::default()
        }
    }

    fn border_style(&self) -> TextStyle {
        TextStyle {
            fg: Some(self.options.theme.border),
            ..TextStyle::default()
        }
    }

    fn blocks(&mut self, blocks: &[Block], depth: usize) {
        for block in blocks {
            self.block(block, depth);
        }
    }

    fn block(&mut self, block: &Block, depth: usize) {
        match block {
            Block::Heading { level, inlines } => self.heading(*level, inlines),
            Block::Paragraph { inlines } => self.paragraph(inlines),
            Block::List {
                ordered,
                start,
                items,
            } => {
                self.list(*ordered, *start, items, depth);
            }
            Block::Quote { blocks } => self.quote(blocks, depth),
            Block::Callout {
                kind,
                title,
                blocks,
            } => {
                self.callout(*kind, title, blocks, depth);
            }
            Block::Code { language, code } => {
                let key = block as *const Block as usize;
                if let Some(lines) = self.prehighlighted.remove(&key) {
                    self.out.extend(lines);
                    self.push_blank();
                } else {
                    self.code_block(language.as_deref(), code);
                }
            }
            Block::Mermaid { code } => self.mermaid_block(code),
            Block::Table {
                alignments,
                header,
                rows,
            } => {
                let lines = table_lines(self.options.theme, self.width, alignments, header, rows);
                self.out.extend(lines);
                self.push_blank();
            }
            Block::Image { alt, src, title: _ } => self.image(alt, src),
            Block::Rule => self.rule(),
            Block::FootnoteDefinition { label, blocks } => {
                self.footnote(label, blocks);
            }
        }
    }

    fn heading(&mut self, level: u8, inlines: &[Inline]) {
        let scale = if self.options.text_sizing {
            match level {
                1 => 3,
                2 | 3 => 2,
                _ => 1,
            }
        } else {
            1
        };

        let mut style = TextStyle {
            fg: Some(self.options.theme.heading(level)),
            bold: true,
            ..TextStyle::default()
        };
        if scale == 1 {
            match level {
                4 => style.underline = true,
                5 => style.dim = true,
                6 => {
                    style.bold = false;
                    style.dim = true;
                }
                _ => {}
            }
        }

        let spans = inline_spans(inlines, style, self.options.theme, !self.options.styled);
        if spans.iter().all(|span| span.text.trim().is_empty()) {
            return;
        }

        let text_width = (self.width / usize::from(scale)).max(1);
        let lines = wrap_spans(spans, text_width, text_width, true);
        for spans in lines {
            self.out
                .push(Line::new(spans, LineKind::Heading(level), scale));
            for _ in 1..scale {
                self.out.push(Line::blank());
            }
        }
        self.push_blank();
    }

    fn paragraph(&mut self, inlines: &[Inline]) {
        let spans = inline_spans(
            inlines,
            self.base_style(),
            self.options.theme,
            !self.options.styled,
        );
        if spans.is_empty() {
            return;
        }
        for spans in wrap_spans(spans, self.width, self.width, true) {
            self.out.push(Line::new(spans, LineKind::Normal, 1));
        }
        self.push_blank();
    }

    fn list(&mut self, ordered: bool, start: usize, items: &[ListItem], depth: usize) {
        let indent = "  ".repeat(depth);
        for (index, item) in items.iter().enumerate() {
            let marker = match (item.checked, ordered) {
                (Some(true), _) => format!("{indent}- [x] "),
                (Some(false), _) => format!("{indent}- [ ] "),
                (None, true) => format!("{indent}{}. ", start + index),
                (None, false) => format!("{indent}- "),
            };
            let first_prefix = Span::new(marker, self.base_style());
            let rest_prefix = Span::new(" ".repeat(first_prefix.width()), self.base_style());

            let (first, rest) = item
                .blocks
                .split_first()
                .map_or((None, &[][..]), |(first, rest)| (Some(first), rest));

            if let Some(Block::Paragraph { inlines }) = first {
                let spans = inline_spans(
                    inlines,
                    self.base_style(),
                    self.options.theme,
                    !self.options.styled,
                );
                let lines = wrap_spans_with_prefixes(
                    spans,
                    self.width,
                    Some(&first_prefix),
                    Some(&rest_prefix),
                    true,
                );
                for spans in lines {
                    self.out.push(Line::new(spans, LineKind::Normal, 1));
                }
                self.blocks_with_prefix(rest, depth + 1, &rest_prefix, false, false);
            } else {
                self.out
                    .push(Line::new(vec![first_prefix], LineKind::Normal, 1));
                self.blocks_with_prefix(
                    item.blocks.as_slice(),
                    depth + 1,
                    &rest_prefix,
                    false,
                    false,
                );
            }
        }
        self.push_blank();
    }

    fn quote(&mut self, blocks: &[Block], depth: usize) {
        let prefix = Span::new(
            "│ ",
            TextStyle {
                fg: Some(self.options.theme.quote),
                ..TextStyle::default()
            },
        );
        self.blocks_with_prefix(blocks, depth, &prefix, true, true);
        self.push_blank();
    }

    fn callout(&mut self, kind: CalloutKind, title: &str, blocks: &[Block], depth: usize) {
        let color = callout_color(self.options.theme, kind);
        let style = TextStyle {
            fg: Some(color),
            bold: true,
            ..TextStyle::default()
        };
        let label = if title.is_empty() {
            kind.label()
        } else {
            title
        };
        self.out.push(Line::new(
            vec![Span::new(format!("▌ {} {}", kind.icon(), label), style)],
            LineKind::Normal,
            1,
        ));
        let prefix = Span::new(
            "│ ",
            TextStyle {
                fg: Some(color),
                ..TextStyle::default()
            },
        );
        self.blocks_with_prefix(blocks, depth, &prefix, true, true);
        self.push_blank();
    }

    fn image(&mut self, alt: &str, src: &str) {
        if self.options.graphics {
            if let Some(asset) = self.options.images.and_then(|images| images.get(src)) {
                self.graphic(asset, alt);
                return;
            }
            if self
                .options
                .pending
                .is_some_and(|pending| pending.contains(src))
            {
                self.placeholder_image(alt, src);
                return;
            }
        }

        let label = if alt.is_empty() { src } else { alt };
        let label = sanitize(label);
        let prefix = if self.options.images_enabled {
            "[Image: "
        } else {
            "[Image omitted: "
        };
        self.out.push(Line::new(
            vec![Span::new(format!("{prefix}{label}]"), self.muted_style())],
            LineKind::Normal,
            1,
        ));
        self.push_blank();
    }

    fn code_block(&mut self, language: Option<&str>, code: &str) {
        let lines = code_lines(
            &self.highlighter,
            self.options.theme,
            self.width,
            language,
            code,
        );
        self.out.extend(lines);
        self.push_blank();
    }

    fn mermaid_block(&mut self, code: &str) {
        let key = image::mermaid::key(code, self.options.theme.dark);
        let state = self.options.mermaid.and_then(|map| map.get(&key));
        match state {
            Some(MermaidState::Pending) => {
                self.placeholder_box("rendering mermaid diagram…", 6);
            }
            Some(MermaidState::Ready) => {
                if let Some(asset) = self.options.images.and_then(|images| images.get(&key)) {
                    self.graphic(asset, "mermaid diagram");
                } else {
                    self.code_block(Some("mermaid"), code);
                }
            }
            Some(MermaidState::Failed(reason)) => {
                self.code_block(Some("mermaid"), code);
                let note = sanitize(&format!("[Mermaid render failed: {reason}]"));
                let note = truncate_text(&note, self.width);
                self.out.push(Line::new(
                    vec![Span::new(note, self.muted_style())],
                    LineKind::Normal,
                    1,
                ));
                self.push_blank();
            }
            None => self.code_block(Some("mermaid"), code),
        }
    }

    fn placeholder_image(&mut self, alt: &str, src: &str) {
        let label = if alt.is_empty() { src } else { alt };
        self.placeholder_box(
            &format!("loading image… {label}"),
            self.options.max_image_rows.clamp(3, 6),
        );
    }

    fn placeholder_box(&mut self, label: &str, rows: usize) {
        let columns = self.width.clamp(10, 80);
        let rows = rows.clamp(3, 6);
        let left = self.width.saturating_sub(columns) / 2;
        let inner = columns.saturating_sub(2);

        let label = sanitize(label);
        let label = truncate_text(&label, inner);
        let label_width = UnicodeWidthStr::width(label.as_str());
        let label_left = inner.saturating_sub(label_width) / 2;
        let label_right = inner.saturating_sub(label_width).saturating_sub(label_left);

        let border = self.border_style();
        let muted = self.muted_style();
        let base = self.base_style();
        for row in 0..rows {
            let mut spans = vec![Span::new(" ".repeat(left), base)];
            if row == 0 {
                spans.push(Span::new(format!("┌{}┐", "─".repeat(inner)), border));
            } else if row + 1 == rows {
                spans.push(Span::new(format!("└{}┘", "─".repeat(inner)), border));
            } else {
                spans.push(Span::new("│", border));
                if row == rows / 2 {
                    spans.push(Span::new(
                        format!(
                            "{}{label}{}",
                            " ".repeat(label_left),
                            " ".repeat(label_right)
                        ),
                        muted,
                    ));
                } else {
                    spans.push(Span::new(" ".repeat(inner), base));
                }
                spans.push(Span::new("│", border));
            }
            self.out.push(Line::new(spans, LineKind::Placeholder, 1));
        }
        self.push_blank();
    }

    fn graphic(&mut self, asset: &ImageAsset, alt: &str) {
        let (columns, rows) = image::display_box(
            asset,
            self.width,
            self.options.max_image_rows,
            self.options.cell_width,
            self.options.cell_height,
        );
        let placement_id = self.next_placement;
        self.next_placement = self.next_placement.wrapping_add(1).max(1);
        let left = self.width.saturating_sub(columns) / 2;

        for row_offset in 0..rows {
            self.out.push(Line::new(
                Vec::new(),
                LineKind::Graphic(GraphicCell {
                    image_id: asset.id,
                    placement_id,
                    columns: u16::try_from(columns).unwrap_or(u16::MAX),
                    rows: u16::try_from(rows).unwrap_or(u16::MAX),
                    row_offset: u16::try_from(row_offset).unwrap_or(u16::MAX),
                    left: u16::try_from(left).unwrap_or(u16::MAX),
                }),
                1,
            ));
        }

        let caption = if alt.trim().is_empty() {
            asset.caption.as_str()
        } else {
            alt
        };
        let caption = sanitize(caption);
        let caption_width = UnicodeWidthStr::width(caption.as_str());
        let caption_left = self.width.saturating_sub(caption_width) / 2;
        if !caption.trim().is_empty() {
            self.out.push(Line::new(
                vec![Span::new(
                    format!("{}{caption}", " ".repeat(caption_left)),
                    self.muted_style(),
                )],
                LineKind::Normal,
                1,
            ));
        }
        self.push_blank();
    }

    fn rule(&mut self) {
        self.out.push(Line::new(
            vec![Span::new("─".repeat(self.width), self.border_style())],
            LineKind::Rule,
            1,
        ));
        self.push_blank();
    }

    fn footnote(&mut self, label: &str, blocks: &[Block]) {
        let style = self.muted_style();
        self.out.push(Line::new(
            vec![Span::new(format!("[^{label}]"), style)],
            LineKind::Normal,
            1,
        ));
        let prefix = Span::new("  ", self.base_style());
        self.blocks_with_prefix(blocks, 1, &prefix, false, true);
        self.push_blank();
    }

    fn blocks_with_prefix(
        &mut self,
        blocks: &[Block],
        depth: usize,
        prefix: &Span,
        prefix_blanks: bool,
        trim_trailing: bool,
    ) {
        if blocks.is_empty() {
            return;
        }
        let original_width = self.width;
        self.width = original_width.saturating_sub(prefix.width()).max(10);
        let start = self.out.len();
        self.blocks(blocks, depth);
        self.width = original_width;

        // Quotes and callouts let the enclosing block provide trailing spacing,
        // then prefix every remaining line, including interior blanks, so the
        // left border stays continuous.
        if trim_trailing {
            while self.out.len() > start && self.out.last().is_some_and(Line::is_blank) {
                self.out.pop();
            }
        }
        for line in &mut self.out[start..] {
            if prefix_blanks || !line.is_blank() {
                line.spans.insert(0, prefix.clone());
            }
        }
    }

    fn push_blank(&mut self) {
        if self.out.last().is_some_and(|line| !line.is_blank()) {
            self.out.push(Line::blank());
        }
    }
}

fn inline_spans(
    inlines: &[Inline],
    base: TextStyle,
    theme: &Theme,
    show_link_targets: bool,
) -> Vec<Span> {
    let mut spans = Vec::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) => push_text(&mut spans, text, base),
            Inline::Code(code) => push_text(
                &mut spans,
                code,
                base.with_fg(theme.inline_code).with_bg(theme.code_bg),
            ),
            Inline::Strong(children) => {
                spans.extend(inline_spans(
                    children,
                    TextStyle { bold: true, ..base },
                    theme,
                    show_link_targets,
                ));
            }
            Inline::Emph(children) => {
                spans.extend(inline_spans(
                    children,
                    TextStyle {
                        italic: true,
                        ..base
                    },
                    theme,
                    show_link_targets,
                ));
            }
            Inline::Strike(children) => {
                spans.extend(inline_spans(
                    children,
                    TextStyle {
                        strike: true,
                        ..base
                    },
                    theme,
                    show_link_targets,
                ));
            }
            Inline::Link { url, children } => {
                let mut link_spans = inline_spans(
                    children,
                    base.with_fg(theme.link).underline(),
                    theme,
                    show_link_targets,
                );
                let url = sanitize_url(url);
                for span in &mut link_spans {
                    span.link = Some(url.clone());
                }
                spans.extend(link_spans);
                if show_link_targets {
                    push_text(
                        &mut spans,
                        &format!(" ({url})"),
                        TextStyle {
                            fg: Some(theme.muted),
                            ..TextStyle::default()
                        },
                    );
                }
            }
            Inline::Image { alt, src, .. } => {
                let label = if alt.is_empty() { src } else { alt };
                push_text(
                    &mut spans,
                    &format!("[Image: {label}]"),
                    TextStyle {
                        fg: Some(theme.muted),
                        dim: true,
                        ..TextStyle::default()
                    },
                );
            }
            Inline::LineBreak => push_text(&mut spans, "\n", base),
            Inline::SoftBreak => push_text(&mut spans, " ", base),
            Inline::FootnoteRef(label) => push_text(
                &mut spans,
                &format!("[^{label}]"),
                TextStyle {
                    fg: Some(theme.muted),
                    dim: true,
                    ..TextStyle::default()
                },
            ),
            Inline::Math(math) => push_text(
                &mut spans,
                &format!("${math}$"),
                base.with_fg(theme.inline_code),
            ),
        }
    }
    spans
}

fn push_text(spans: &mut Vec<Span>, text: &str, style: TextStyle) {
    let text = sanitize(text);
    if !text.is_empty() {
        spans.push(Span::new(text, style));
    }
}

#[derive(Debug, Clone)]
struct Cell {
    text: String,
    style: TextStyle,
    link: Option<String>,
    width: usize,
    space: bool,
    newline: bool,
}

fn cells_from_spans(spans: &[Span]) -> Vec<Cell> {
    let mut cells = Vec::new();
    for span in spans {
        for grapheme in UnicodeSegmentation::graphemes(span.text.as_str(), true) {
            if grapheme == "\n" {
                cells.push(Cell {
                    text: "\n".to_string(),
                    style: span.style,
                    link: span.link.clone(),
                    width: 0,
                    space: false,
                    newline: true,
                });
                continue;
            }
            let width = UnicodeWidthStr::width(grapheme);
            cells.push(Cell {
                text: grapheme.to_string(),
                style: span.style,
                link: span.link.clone(),
                width,
                space: grapheme.chars().all(char::is_whitespace),
                newline: false,
            });
        }
    }
    cells
}

fn wrap_cells(
    cells: Vec<Cell>,
    first_width: usize,
    rest_width: usize,
    trim_leading: bool,
) -> Vec<Vec<Cell>> {
    let mut lines = Vec::new();
    let mut current: Vec<Cell> = Vec::new();
    let mut current_width = 0;
    let mut limit = first_width.max(1);
    let mut index = 0;

    while index < cells.len() {
        let cell = cells[index].clone();
        if cell.newline {
            lines.push(mem::take(&mut current));
            current_width = 0;
            limit = rest_width.max(1);
            index += 1;
            continue;
        }
        if trim_leading && cell.space && current.is_empty() {
            index += 1;
            continue;
        }
        if current_width + cell.width > limit && !current.is_empty() {
            if let Some(space) = current.iter().rposition(|cell| cell.space) {
                if space > 0 {
                    let mut remainder = current.split_off(space + 1);
                    while current.last().is_some_and(|cell| cell.space) {
                        current.pop();
                    }
                    lines.push(mem::take(&mut current));
                    current = mem::take(&mut remainder);
                    if trim_leading {
                        while current.first().is_some_and(|cell| cell.space) {
                            current.remove(0);
                        }
                    }
                    current_width = current.iter().map(|cell| cell.width).sum();
                    limit = rest_width.max(1);
                    continue;
                }
            }
            lines.push(mem::take(&mut current));
            current_width = 0;
            limit = rest_width.max(1);
            if cell.space {
                index += 1;
                continue;
            }
        }
        current_width += cell.width;
        current.push(cell);
        index += 1;
    }

    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

fn spans_from_cells(cells: Vec<Cell>) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for cell in cells {
        if cell.newline {
            continue;
        }
        if let Some(last) = spans.last_mut() {
            if last.style == cell.style && last.link == cell.link {
                last.text.push_str(&cell.text);
                continue;
            }
        }
        spans.push(Span {
            text: cell.text,
            style: cell.style,
            link: cell.link,
        });
    }
    spans
}

fn wrap_spans(
    spans: Vec<Span>,
    first_width: usize,
    rest_width: usize,
    trim_leading: bool,
) -> Vec<Vec<Span>> {
    let cells = cells_from_spans(&spans);
    wrap_cells(cells, first_width, rest_width, trim_leading)
        .into_iter()
        .map(spans_from_cells)
        .collect()
}

fn wrap_spans_with_prefixes(
    spans: Vec<Span>,
    width: usize,
    first_prefix: Option<&Span>,
    rest_prefix: Option<&Span>,
    trim_leading: bool,
) -> Vec<Vec<Span>> {
    let first_width = width
        .saturating_sub(first_prefix.map_or(0, Span::width))
        .max(1);
    let rest_width = width
        .saturating_sub(rest_prefix.map_or(0, Span::width))
        .max(1);
    let mut lines = wrap_spans(spans, first_width, rest_width, trim_leading);
    for (index, line) in lines.iter_mut().enumerate() {
        let prefix = if index == 0 {
            first_prefix
        } else {
            rest_prefix
        };
        if let Some(prefix) = prefix {
            line.insert(0, prefix.clone());
        }
    }
    lines
}

fn code_lines(
    highlighter: &Highlighter,
    theme: &Theme,
    width: usize,
    language: Option<&str>,
    code: &str,
) -> Vec<Line> {
    let width = width.max(4);
    let inner_width = width.saturating_sub(4).max(1);
    let rest_width = inner_width.saturating_sub(2);
    let syntax = highlighter.syntax(language);
    let mut highlighter_state = highlighter.highlighter(syntax);
    let mut lines = Vec::new();

    lines.push(code_top_border(theme, width, language));
    let source_lines: Vec<&str> = if code.is_empty() {
        vec![""]
    } else {
        code.lines().collect()
    };

    for source in source_lines {
        let source = sanitize(source);
        let ranges = highlighter_state
            .highlight_line(&source, highlighter.syntax_set())
            .unwrap_or_else(|_| vec![(syntect::highlighting::Style::default(), source.as_str())]);
        let mut spans = highlighter.spans(&ranges);
        if spans.is_empty() {
            spans.push(Span::new(
                String::new(),
                TextStyle {
                    bg: Some(theme.code_bg),
                    ..TextStyle::default()
                },
            ));
        }
        for span in &mut spans {
            span.style.bg = Some(theme.code_bg);
            if span.style.fg.is_none() {
                span.style.fg = Some(theme.code_fg);
            }
        }

        let wrapped = wrap_spans(spans, inner_width, rest_width, false);
        for (index, mut content) in wrapped.into_iter().enumerate() {
            if index > 0 {
                content.insert(
                    0,
                    Span::new(
                        "↪ ",
                        TextStyle {
                            fg: Some(theme.muted),
                            ..TextStyle::default()
                        },
                    ),
                );
            }
            lines.push(code_content_line(theme, inner_width, content));
        }
    }

    lines.push(code_bottom_border(theme, width));
    lines
}

fn code_top_border(theme: &Theme, width: usize, language: Option<&str>) -> Line {
    let border = TextStyle {
        fg: Some(theme.border),
        ..TextStyle::default()
    };
    let mut spans = vec![Span::new("┌", border)];
    if let Some(language) = language.filter(|language| !language.trim().is_empty()) {
        let label = format!(" {} ", language.trim());
        let label_width = UnicodeWidthStr::width(label.as_str());
        let dashes = width.saturating_sub(2 + label_width);
        spans.push(Span::new(
            label,
            TextStyle {
                fg: Some(theme.muted),
                ..TextStyle::default()
            },
        ));
        spans.push(Span::new("─".repeat(dashes), border));
    } else {
        spans.push(Span::new("─".repeat(width.saturating_sub(2)), border));
    }
    spans.push(Span::new("┐", border));
    Line::new(spans, LineKind::Code, 1)
}

fn code_bottom_border(theme: &Theme, width: usize) -> Line {
    let border = TextStyle {
        fg: Some(theme.border),
        ..TextStyle::default()
    };
    Line::new(
        vec![
            Span::new("└", border),
            Span::new("─".repeat(width.saturating_sub(2)), border),
            Span::new("┘", border),
        ],
        LineKind::Code,
        1,
    )
}

fn code_content_line(theme: &Theme, inner_width: usize, content: Vec<Span>) -> Line {
    let border = TextStyle {
        fg: Some(theme.border),
        ..TextStyle::default()
    };
    let content_width: usize = content.iter().map(Span::width).sum();
    let padding = inner_width.saturating_sub(content_width);
    let mut spans = vec![Span::new("│ ", border)];
    spans.extend(content);
    spans.push(Span::new(
        " ".repeat(padding),
        TextStyle {
            bg: Some(theme.code_bg),
            ..TextStyle::default()
        },
    ));
    spans.push(Span::new(" │", border));
    Line::new(spans, LineKind::Code, 1)
}

fn table_lines(
    theme: &Theme,
    width: usize,
    alignments: &[TableAlign],
    header: &[Vec<Inline>],
    rows: &[Vec<Vec<Inline>>],
) -> Vec<Line> {
    let columns = header
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(alignments.len());
    if columns == 0 {
        return Vec::new();
    }

    let mut natural = vec![3_usize; columns];
    for (column, width) in natural.iter_mut().enumerate() {
        let header_width = header
            .get(column)
            .map(|cell| UnicodeWidthStr::width(plain_text(cell).as_str()))
            .unwrap_or(0);
        let row_width = rows
            .iter()
            .filter_map(|row| row.get(column))
            .map(|cell| UnicodeWidthStr::width(plain_text(cell).as_str()))
            .max()
            .unwrap_or(0);
        *width = header_width.max(row_width).max(3);
    }

    let overhead = columns.saturating_mul(3) + 1;
    let available = width.saturating_sub(overhead).max(columns * 3);
    let natural_total: usize = natural.iter().sum();
    let widths = if natural_total <= available {
        natural
    } else {
        let mut widths = vec![3_usize; columns];
        let extra: Vec<usize> = natural
            .iter()
            .map(|width| width.saturating_sub(3))
            .collect();
        let extra_total: usize = extra.iter().sum();
        let remaining = available.saturating_sub(columns * 3);
        if extra_total > 0 {
            for (index, amount) in extra.iter().enumerate() {
                if let Some(share) = amount.saturating_mul(remaining).checked_div(extra_total) {
                    widths[index] += share;
                }
            }
        }
        let used: usize = widths.iter().sum();
        let mut leftover = available.saturating_sub(used);
        for width in &mut widths {
            if leftover == 0 {
                break;
            }
            *width += 1;
            leftover -= 1;
        }
        widths
    };

    let border = TextStyle {
        fg: Some(theme.border),
        ..TextStyle::default()
    };
    let body = TextStyle {
        fg: Some(theme.body),
        ..TextStyle::default()
    };
    let header_style = TextStyle {
        fg: Some(theme.table_header),
        bold: true,
        ..TextStyle::default()
    };
    let mut lines = Vec::new();
    lines.push(table_border(&widths, '┌', '┬', '┐', border));
    if !header.is_empty() {
        lines.extend(table_row(
            header,
            &widths,
            alignments,
            header_style,
            border,
            theme,
        ));
        lines.push(table_border(&widths, '├', '┼', '┤', border));
    }
    for row in rows {
        lines.extend(table_row(row, &widths, alignments, body, border, theme));
    }
    lines.push(table_border(&widths, '└', '┴', '┘', border));
    lines
}

fn table_border(widths: &[usize], left: char, middle: char, right: char, style: TextStyle) -> Line {
    let mut spans = vec![Span::new(left.to_string(), style)];
    for (index, width) in widths.iter().enumerate() {
        spans.push(Span::new("─".repeat(width + 2), style));
        spans.push(Span::new(
            if index + 1 == widths.len() {
                right
            } else {
                middle
            }
            .to_string(),
            style,
        ));
    }
    Line::new(spans, LineKind::Table, 1)
}

fn table_row(
    row: &[Vec<Inline>],
    widths: &[usize],
    alignments: &[TableAlign],
    cell_style: TextStyle,
    border: TextStyle,
    theme: &Theme,
) -> Vec<Line> {
    let mut wrapped: Vec<Vec<Vec<Span>>> = Vec::with_capacity(widths.len());
    for (column, width) in widths.iter().enumerate() {
        let spans = row.get(column).map_or_else(Vec::new, |cell| {
            inline_spans(cell, cell_style, theme, false)
        });
        let mut lines = wrap_spans(spans, *width, *width, true);
        if lines.is_empty() {
            lines.push(Vec::new());
        }
        wrapped.push(lines);
    }

    let row_height = wrapped.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let mut lines = Vec::new();
    for row_index in 0..row_height {
        let mut spans = vec![Span::new("│", border)];
        for (column, width) in widths.iter().enumerate() {
            let cell = wrapped
                .get(column)
                .and_then(|lines| lines.get(row_index))
                .cloned()
                .unwrap_or_default();
            let alignment = alignments.get(column).copied().unwrap_or(TableAlign::None);
            let aligned = align_spans(cell, *width, alignment, cell_style);
            spans.push(Span::new(" ", cell_style));
            spans.extend(aligned);
            spans.push(Span::new(" ", cell_style));
            spans.push(Span::new("│", border));
        }
        lines.push(Line::new(merge_spans(spans), LineKind::Table, 1));
    }
    lines
}

fn merge_spans(spans: Vec<Span>) -> Vec<Span> {
    let mut merged: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        if let Some(last) = merged.last_mut() {
            if last.style == span.style && last.link == span.link {
                last.text.push_str(&span.text);
                continue;
            }
        }
        merged.push(span);
    }
    merged
}

fn align_spans(
    spans: Vec<Span>,
    width: usize,
    alignment: TableAlign,
    padding_style: TextStyle,
) -> Vec<Span> {
    let used: usize = spans.iter().map(Span::width).sum();
    let padding = width.saturating_sub(used);
    let (left, right) = match alignment {
        TableAlign::Right => (padding, 0),
        TableAlign::Center => (padding / 2, padding - padding / 2),
        TableAlign::None | TableAlign::Left => (0, padding),
    };

    let mut aligned = Vec::with_capacity(spans.len() + 2);
    if left > 0 {
        aligned.push(Span::new(" ".repeat(left), padding_style));
    }
    aligned.extend(spans);
    if right > 0 {
        aligned.push(Span::new(" ".repeat(right), padding_style));
    }
    aligned
}

fn callout_color(theme: &Theme, kind: CalloutKind) -> Rgb {
    match kind {
        CalloutKind::Note => theme.callouts.note,
        CalloutKind::Tip => theme.callouts.tip,
        CalloutKind::Important => theme.callouts.important,
        CalloutKind::Warning => theme.callouts.warning,
        CalloutKind::Caution => theme.callouts.caution,
    }
}

fn truncate_text(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0_usize;
    for character in text.chars() {
        let character_width = UnicodeWidthChar::width(character).unwrap_or(0);
        if used.saturating_add(character_width) > width {
            break;
        }
        out.push(character);
        used = used.saturating_add(character_width);
    }
    out
}

fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\n' => out.push('\n'),
            '\t' => out.push_str("    "),
            character if character.is_control() => {}
            character => out.push(character),
        }
    }
    out
}

fn sanitize_url(url: &str) -> String {
    url.chars()
        .filter(|character| !character.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, sync::Arc};

    use super::{LayoutOptions, Line, LineKind, Span, TextStyle, layout, source_lines, wrap_spans};
    use crate::{
        doc::parse,
        image::{ImageAsset, ImageMap, MermaidMap, MermaidState, mermaid},
        theme::Theme,
    };

    fn options<'a>(theme: &'a Theme, width: usize, text_sizing: bool) -> LayoutOptions<'a> {
        LayoutOptions {
            width,
            text_sizing,
            images_enabled: true,
            graphics: false,
            images: None,
            pending: None,
            mermaid: None,
            max_image_rows: 30,
            cell_width: 8,
            cell_height: 17,
            styled: true,
            theme,
        }
    }

    #[test]
    fn source_lines_expand_tabs_wrap_and_keep_blank_lines() {
        let theme = Theme::dark();
        let lines = source_lines(
            "\tcode and a long line that wraps around the width\n\nlast\n",
            20,
            &theme,
        );

        assert!(lines[0].plain_text().starts_with("    code"));
        assert!(lines.iter().all(|line| line.width() <= 20));
        assert!(lines.iter().any(Line::is_blank));
        assert!(lines.iter().any(|line| line.plain_text() == "last"));
    }

    #[test]
    fn table_cells_keep_emphasis_and_links() {
        let document =
            parse("| Head | Link |\n| --- | --- |\n| **bold** | [site](https://example.com) |\n");
        let theme = Theme::dark();
        let render = layout(&document, &options(&theme, 60, false));

        let bold = render
            .lines
            .iter()
            .find(|line| line.plain_text().contains("bold"))
            .expect("bold cell");
        assert!(
            bold.spans
                .iter()
                .any(|span| span.style.bold && span.text.contains("bold"))
        );

        let link = render
            .lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.link.as_deref() == Some("https://example.com"))
            .expect("link cell");
        assert!(link.text.contains("site"));
    }

    #[test]
    fn table_lines_stay_within_the_article_width() {
        let document = parse(
            "| First column | Second column | Third column |\n| --- | --- | --- |\n| a long value that wraps | another long value | 42 |\n",
        );
        let theme = Theme::dark();
        for width in [20, 30, 40, 60, 100] {
            let render = layout(&document, &options(&theme, width, false));
            assert!(
                render.lines.iter().all(|line| line.width() <= width),
                "table exceeded width {width}"
            );
        }
    }

    #[test]
    fn quote_blank_lines_keep_the_prefix() {
        let document = parse("> first paragraph\n>\n> second paragraph\n");
        let theme = Theme::dark();
        let render = layout(&document, &options(&theme, 40, false));

        let start = render
            .lines
            .iter()
            .position(|line| line.plain_text().starts_with('│'))
            .expect("quote start");
        let end = render
            .lines
            .iter()
            .rposition(|line| line.plain_text().starts_with('│'))
            .expect("quote end");
        assert!(end > start);
        for line in &render.lines[start..=end] {
            assert!(
                line.plain_text().starts_with('│'),
                "missing quote prefix on {:?}",
                line.plain_text()
            );
        }
    }

    #[test]
    fn nested_callouts_keep_compound_prefixes() {
        let document = parse("> [!NOTE]\n> outer\n>\n> > [!TIP]\n> > inner\n");
        let theme = Theme::dark();
        let render = layout(&document, &options(&theme, 40, false));

        let inner = render
            .lines
            .iter()
            .find(|line| line.plain_text().contains("inner"))
            .expect("inner callout body");
        assert!(
            inner.plain_text().starts_with("│ │ "),
            "nested callout prefix: {:?}",
            inner.plain_text()
        );
    }

    #[test]
    fn parallel_code_highlighting_matches_the_sequential_result() {
        let mut text = String::new();
        for index in 0..20 {
            text.push_str(&format!(
                "```rust\nfn f{index}() {{ println!(\"{index}\"); }}\n```\n\n"
            ));
        }
        let document = parse(&text);
        let theme = Theme::dark();
        let layout_options = options(&theme, 60, false);

        let mut jobs = Vec::new();
        super::collect_code_jobs(&document.blocks, &mut jobs);
        assert_eq!(jobs.len(), 20);

        let sequential = super::highlight_jobs(&jobs, &layout_options, 1);
        let parallel = super::highlight_jobs(&jobs, &layout_options, 4);
        assert_eq!(sequential.len(), 20);
        assert_eq!(sequential, parallel);
    }

    #[test]
    fn wraps_long_paragraphs() {
        let spans = vec![Span::new(
            "word word word word word word",
            TextStyle::default(),
        )];
        let lines = wrap_spans(spans, 12, 12, true);
        assert!(lines.len() > 1);
        assert!(
            lines
                .iter()
                .all(|line| { line.iter().map(Span::width).sum::<usize>() <= 12 })
        );
    }

    #[test]
    fn headings_scale_when_text_sizing_is_enabled() {
        let document = parse("# Title\n\nBody\n");
        let theme = Theme::dark();
        let render = layout(&document, &options(&theme, 40, true));
        let heading = render
            .lines
            .iter()
            .find(|line| matches!(line.kind, LineKind::Heading(1)))
            .expect("heading");
        assert_eq!(heading.scale, 3);
        assert!(render.lines.iter().any(|line| line.is_blank()));
    }

    #[test]
    fn headings_do_not_scale_without_text_sizing() {
        let document = parse("# Title\n");
        let theme = Theme::dark();
        let render = layout(&document, &options(&theme, 40, false));
        let heading = render
            .lines
            .iter()
            .find(|line| matches!(line.kind, LineKind::Heading(1)))
            .expect("heading");
        assert_eq!(heading.scale, 1);
    }

    #[test]
    fn tables_and_code_wrap_within_width() {
        let document = parse(
            "| A very long heading | B |\n|---|---|\n| value | another long value |\n\n```rust\nlet x = \"a very long string that should wrap inside the box\";\n```\n",
        );
        let theme = Theme::dark();
        let render = layout(&document, &options(&theme, 40, false));
        for line in render.lines {
            assert!(line.width() <= 40, "line too wide: {:?}", line.plain_text());
        }
    }

    #[test]
    fn pending_remote_images_reserve_a_placeholder_box() {
        let document = parse("![Tea](https://example.com/tea.jpg)\n\nAfter\n");
        let theme = Theme::dark();
        let mut pending = HashSet::new();
        pending.insert("https://example.com/tea.jpg".to_string());
        let render = layout(
            &document,
            &LayoutOptions {
                width: 60,
                text_sizing: false,
                images_enabled: true,
                graphics: true,
                images: None,
                pending: Some(&pending),
                mermaid: None,
                max_image_rows: 30,
                cell_width: 8,
                cell_height: 17,
                styled: true,
                theme: &theme,
            },
        );

        let placeholders = render
            .lines
            .iter()
            .filter(|line| matches!(line.kind, LineKind::Placeholder))
            .count();
        assert!(placeholders >= 3);
        assert!(
            render
                .lines
                .iter()
                .any(|line| line.plain_text().contains("loading image"))
        );
        assert!(
            render
                .lines
                .iter()
                .all(|line| !matches!(line.kind, LineKind::Graphic(_)))
        );
    }

    #[test]
    fn mermaid_pending_uses_a_placeholder_and_failure_falls_back_to_code() {
        let document = parse("```mermaid\ngraph TD; A-->B;\n```\n\nAfter\n");
        let theme = Theme::dark();
        let source = "graph TD; A-->B;";
        let mermaid_key = mermaid::key(source, true);
        let mut states = MermaidMap::new();
        states.insert(mermaid_key.clone(), MermaidState::Pending);

        let render = layout(
            &document,
            &LayoutOptions {
                width: 60,
                text_sizing: false,
                images_enabled: true,
                graphics: true,
                images: None,
                pending: None,
                mermaid: Some(&states),
                max_image_rows: 30,
                cell_width: 8,
                cell_height: 17,
                styled: true,
                theme: &theme,
            },
        );
        assert!(
            render
                .lines
                .iter()
                .any(|line| line.plain_text().contains("rendering mermaid"))
        );
        assert!(
            render
                .lines
                .iter()
                .any(|line| matches!(line.kind, LineKind::Placeholder))
        );

        states.insert(
            mermaid_key,
            MermaidState::Failed("renderer failed".to_string()),
        );
        let render = layout(
            &document,
            &LayoutOptions {
                width: 60,
                text_sizing: false,
                images_enabled: true,
                graphics: true,
                images: None,
                pending: None,
                mermaid: Some(&states),
                max_image_rows: 30,
                cell_width: 8,
                cell_height: 17,
                styled: true,
                theme: &theme,
            },
        );
        let text: String = render
            .lines
            .iter()
            .map(|line| line.plain_text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("graph TD"));
        assert!(text.contains("Mermaid render failed"));
    }

    #[test]
    fn graphics_reserve_rows_and_keep_the_caption() {
        let document = parse("![Diagram](pic.png)\n\nAfter\n");
        let theme = Theme::dark();
        let mut images = ImageMap::new();
        images.insert(
            "pic.png".to_string(),
            Arc::new(ImageAsset {
                id: 42,
                source: "pic.png".to_string(),
                pixel_width: 800,
                pixel_height: 600,
                png: Vec::new(),
                caption: "pic.png".to_string(),
            }),
        );
        let render = layout(
            &document,
            &LayoutOptions {
                width: 40,
                text_sizing: false,
                images_enabled: true,
                graphics: true,
                images: Some(&images),
                pending: None,
                mermaid: None,
                max_image_rows: 30,
                cell_width: 8,
                cell_height: 17,
                styled: true,
                theme: &theme,
            },
        );

        let graphics: Vec<_> = render
            .lines
            .iter()
            .filter_map(|line| match line.kind {
                LineKind::Graphic(cell) => Some(cell),
                _ => None,
            })
            .collect();
        assert!(!graphics.is_empty());
        assert_eq!(graphics[0].image_id, 42);
        assert_eq!(graphics[0].row_offset, 0);
        assert!(
            graphics
                .iter()
                .all(|cell| cell.placement_id == graphics[0].placement_id)
        );
        assert!(
            render
                .lines
                .iter()
                .any(|line| line.plain_text().contains("Diagram"))
        );
    }
}
