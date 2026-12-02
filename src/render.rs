//! Minimal plain/styled Markdown rendering for M0.
//!
//! This module is intentionally a stepping stone: M1 replaces it with the
//! document IR and full layout engine. It still establishes the contract that
//! piped output never contains terminal escapes unless explicitly forced.

use comrak::{
    Arena, Options,
    nodes::{AstNode, ListType, NodeValue},
    parse_document,
};
use textwrap::wrap;

/// Rendering options shared by the TUI and stream paths.
#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    pub width: usize,
    pub styled: bool,
    pub images_enabled: bool,
}

/// Render Markdown to plain or ANSI-styled text.
#[must_use]
pub fn render_document(markdown: &str, options: RenderOptions) -> String {
    let arena = Arena::new();
    let mut parser_options = Options::default();
    parser_options.extension.table = true;
    parser_options.extension.strikethrough = true;
    parser_options.extension.autolink = true;
    parser_options.extension.tasklist = true;
    parser_options.extension.footnotes = true;
    parser_options.extension.description_lists = true;
    parser_options.extension.front_matter_delimiter = Some("---".to_string());

    let root = parse_document(&arena, markdown, &parser_options);
    let renderer = Renderer {
        width: if options.styled {
            0
        } else {
            options.width.max(10)
        },
        styled: options.styled,
        images_enabled: options.images_enabled,
    };
    let mut out = String::new();
    renderer.render_blocks(root, &mut out, 0);

    let trimmed = out.trim_end();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}\n")
    }
}

struct Renderer {
    width: usize,
    styled: bool,
    images_enabled: bool,
}

impl Renderer {
    fn render_blocks<'a>(&self, parent: &'a AstNode<'a>, out: &mut String, depth: usize) {
        for child in parent.children() {
            self.render_block(child, out, depth);
        }
    }

    fn render_block<'a>(&self, node: &'a AstNode<'a>, out: &mut String, depth: usize) {
        let value = node.data.borrow().value.clone();
        match value {
            NodeValue::Document => self.render_blocks(node, out, depth),
            NodeValue::Paragraph => {
                let text = self.render_inlines_to_string(node);
                self.push_wrapped(&text, out);
                out.push('\n');
            }
            NodeValue::Heading(heading) => {
                let text = self.render_inlines_to_string(node);
                let prefix = "#".repeat(usize::from(heading.level.clamp(1, 6)));
                let line = format!("{prefix} {text}");
                if self.styled {
                    out.push_str("\x1b[1m");
                    out.push_str(&line);
                    out.push_str("\x1b[0m\n\n");
                } else {
                    out.push_str(&line);
                    out.push_str("\n\n");
                }
            }
            NodeValue::CodeBlock(code) => {
                let info = sanitize(code.info.trim());
                out.push_str("```");
                out.push_str(&info);
                out.push('\n');
                out.push_str(&sanitize(code.literal.trim_end_matches('\n')));
                out.push_str("\n```\n\n");
            }
            NodeValue::HtmlBlock(html) => {
                out.push_str(&sanitize(html.literal.trim_end()));
                out.push_str("\n\n");
            }
            NodeValue::ThematicBreak => out.push_str("---\n\n"),
            NodeValue::BlockQuote | NodeValue::MultilineBlockQuote(_) => {
                self.render_quote(node, out, depth);
            }
            NodeValue::List(list) => self.render_list(node, list.list_type, list.start, out, depth),
            NodeValue::Item(_) => self.render_blocks(node, out, depth),
            NodeValue::TaskItem(task) => {
                out.push_str(if task.symbol.is_some() {
                    "[x] "
                } else {
                    "[ ] "
                });
                self.render_blocks(node, out, depth);
            }
            NodeValue::Table(_) => self.render_table(node, out),
            NodeValue::TableRow(_) | NodeValue::TableCell => self.render_blocks(node, out, depth),
            NodeValue::FootnoteDefinition(definition) => {
                out.push_str("[^");
                out.push_str(&sanitize(&definition.name));
                out.push_str("]: ");
                self.render_blocks(node, out, depth);
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            NodeValue::FrontMatter(_) => {}
            NodeValue::DescriptionList
            | NodeValue::DescriptionItem(_)
            | NodeValue::DescriptionTerm
            | NodeValue::DescriptionDetails => self.render_blocks(node, out, depth),
            _ => self.render_blocks(node, out, depth),
        }
    }

    fn render_quote<'a>(&self, node: &'a AstNode<'a>, out: &mut String, depth: usize) {
        let mut inner = String::new();
        self.render_blocks(node, &mut inner, depth);
        for line in inner.trim_end().lines() {
            out.push_str("> ");
            out.push_str(line);
            out.push('\n');
        }
        out.push('\n');
    }

    fn render_list<'a>(
        &self,
        node: &'a AstNode<'a>,
        list_type: ListType,
        start: usize,
        out: &mut String,
        depth: usize,
    ) {
        let indent = "  ".repeat(depth);
        for (index, item) in node.children().enumerate() {
            let is_task = match item.data.borrow().value {
                NodeValue::TaskItem(task) => Some(task.symbol.is_some()),
                _ => None,
            };
            let mut inner = String::new();
            self.render_blocks(item, &mut inner, depth + 1);
            let inner = inner.trim_end();
            if inner.is_empty() {
                continue;
            }

            let marker = match list_type {
                ListType::Bullet => format!("{indent}- "),
                ListType::Ordered => format!("{indent}{}. ", start.max(1) + index),
            };
            let bullet = match is_task {
                Some(true) => format!("{marker}[x] "),
                Some(false) => format!("{marker}[ ] "),
                None => marker,
            };
            let padding = " ".repeat(bullet.chars().count());
            let mut lines = inner.lines();
            if let Some(first) = lines.next() {
                out.push_str(&bullet);
                out.push_str(first);
                out.push('\n');
            }
            for line in lines {
                out.push_str(&padding);
                out.push_str(line);
                out.push('\n');
            }
        }
        out.push('\n');
    }

    fn render_table<'a>(&self, node: &'a AstNode<'a>, out: &mut String) {
        let plain = Renderer {
            width: 0,
            styled: false,
            images_enabled: self.images_enabled,
        };
        let rows: Vec<Vec<String>> = node
            .children()
            .map(|row| {
                row.children()
                    .map(|cell| plain.render_inlines_to_string(cell).trim().to_string())
                    .collect()
            })
            .collect();

        if rows.is_empty() {
            return;
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let widths: Vec<usize> = (0..columns)
            .map(|column| {
                rows.iter()
                    .filter_map(|row| row.get(column))
                    .map(|cell| cell.chars().count())
                    .max()
                    .unwrap_or(0)
            })
            .collect();

        for (row_index, row) in rows.iter().enumerate() {
            out.push('|');
            for (column, width) in widths.iter().enumerate() {
                let cell = row.get(column).map_or("", String::as_str);
                out.push(' ');
                out.push_str(cell);
                out.push_str(&" ".repeat(width.saturating_sub(cell.chars().count())));
                out.push_str(" |");
            }
            out.push('\n');
            if row_index == 0 {
                out.push('|');
                for width in &widths {
                    out.push(' ');
                    out.push_str(&"-".repeat((*width).max(3)));
                    out.push_str(" |");
                }
                out.push('\n');
            }
        }
        out.push('\n');
    }

    fn render_inlines_to_string<'a>(&self, node: &'a AstNode<'a>) -> String {
        let mut out = String::new();
        for child in node.children() {
            self.render_inline(child, &mut out);
        }
        out
    }

    fn render_inlines<'a>(&self, node: &'a AstNode<'a>, out: &mut String) {
        for child in node.children() {
            self.render_inline(child, out);
        }
    }

    fn render_inline<'a>(&self, node: &'a AstNode<'a>, out: &mut String) {
        let value = node.data.borrow().value.clone();
        match value {
            NodeValue::Text(text) => out.push_str(&sanitize(&text)),
            NodeValue::SoftBreak => out.push(' '),
            NodeValue::LineBreak => out.push('\n'),
            NodeValue::Code(code) => {
                if self.styled {
                    out.push_str("\x1b[7m");
                    out.push_str(&sanitize(&code.literal));
                    out.push_str("\x1b[27m");
                } else {
                    out.push('`');
                    out.push_str(&sanitize(&code.literal));
                    out.push('`');
                }
            }
            NodeValue::HtmlInline(html) => out.push_str(&sanitize(&html)),
            NodeValue::Strong => self.styled_children(node, "\x1b[1m", "\x1b[22m", out),
            NodeValue::Emph => self.styled_children(node, "\x1b[3m", "\x1b[23m", out),
            NodeValue::Strikethrough => self.styled_children(node, "\x1b[9m", "\x1b[29m", out),
            NodeValue::Link(link) => {
                let label = self.render_inlines_to_string(node);
                let url = sanitize_url(&link.url);
                if self.styled {
                    out.push_str("\x1b]8;;");
                    out.push_str(&url);
                    out.push_str("\x1b\\\x1b[4m");
                    out.push_str(&label);
                    out.push_str("\x1b[24m\x1b]8;;\x1b\\");
                } else if label.trim() == url {
                    out.push_str(&label);
                } else {
                    out.push_str(&label);
                    out.push_str(" (");
                    out.push_str(&url);
                    out.push(')');
                }
            }
            NodeValue::Image(link) => {
                let alt = self.render_inlines_to_string(node);
                let alt = alt.trim();
                let label = if alt.is_empty() {
                    link.url.as_str()
                } else {
                    alt
                };
                if self.images_enabled {
                    out.push_str("[Image: ");
                } else {
                    out.push_str("[Image omitted: ");
                }
                out.push_str(&sanitize(label));
                if !self.styled && !link.url.is_empty() {
                    out.push_str(" (");
                    out.push_str(&sanitize_url(&link.url));
                    out.push(')');
                }
                out.push(']');
            }
            NodeValue::FootnoteReference(reference) => {
                out.push_str("[^");
                out.push_str(&sanitize(&reference.name));
                out.push(']');
            }
            NodeValue::Math(math) => {
                let delimiter = if math.display_math { "$$" } else { "$" };
                out.push_str(delimiter);
                out.push_str(&sanitize(&math.literal));
                out.push_str(delimiter);
            }
            _ => self.render_inlines(node, out),
        }
    }

    fn styled_children<'a>(
        &self,
        node: &'a AstNode<'a>,
        open: &str,
        close: &str,
        out: &mut String,
    ) {
        if self.styled {
            out.push_str(open);
        }
        self.render_inlines(node, out);
        if self.styled {
            out.push_str(close);
        }
    }

    fn push_wrapped(&self, text: &str, out: &mut String) {
        if self.width == 0 {
            out.push_str(text);
            return;
        }
        for line in text.lines() {
            if line.is_empty() {
                out.push('\n');
                continue;
            }
            for wrapped in wrap(line, self.width) {
                out.push_str(&wrapped);
                out.push('\n');
            }
        }
        if text.ends_with('\n') {
            out.push('\n');
        }
    }
}

fn sanitize(text: &str) -> String {
    text.chars()
        .filter(|character| *character == '\n' || *character == '\t' || !character.is_control())
        .collect()
}

fn sanitize_url(url: &str) -> String {
    url.chars()
        .filter(|character| !character.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{RenderOptions, render_document};

    fn plain(markdown: &str, width: usize) -> String {
        render_document(
            markdown,
            RenderOptions {
                width,
                styled: false,
                images_enabled: true,
            },
        )
    }

    fn styled(markdown: &str) -> String {
        render_document(
            markdown,
            RenderOptions {
                width: 0,
                styled: true,
                images_enabled: true,
            },
        )
    }

    #[test]
    fn plain_output_has_no_escapes() {
        let output = plain(
            "# Hello\n\n**bold** and *italic* with [a link](https://example.com)\n",
            80,
        );
        assert!(output.contains("# Hello"));
        assert!(output.contains("bold"));
        assert!(output.contains("https://example.com"));
        assert!(!output.contains('\x1b'));
    }

    #[test]
    fn styled_output_has_ansi_and_osc8() {
        let output = styled("# Hello\n\n[link](https://example.com)\n");
        assert!(output.contains("\x1b[1m"));
        assert!(output.contains("\x1b]8;;https://example.com"));
    }

    #[test]
    fn renders_code_tables_lists_and_images() {
        let output = plain(
            "- one\n- [x] two\n\n```rust\nfn main() {}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n![alt](pic.png)\n",
            80,
        );
        assert!(output.contains("- one"));
        assert!(output.contains("[x] two"));
        assert!(output.contains("```rust"));
        assert!(output.contains("| a | b |"));
        assert!(output.contains("[Image: alt"));
    }

    #[test]
    fn wraps_plain_paragraphs() {
        let output = plain("word word word word word word word word\n", 20);
        assert!(output.lines().all(|line| line.chars().count() <= 20));
    }

    #[test]
    fn strips_control_characters() {
        let output = plain("hello \u{1b}[31m world\n", 80);
        assert!(!output.contains('\x1b'));
    }
}
