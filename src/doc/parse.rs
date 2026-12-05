use comrak::{
    Arena, Options,
    nodes::{AlertType, AstNode, ListType, NodeValue, TableAlignment},
    parse_document,
};

use super::model::{Block, CalloutKind, Document, Inline, ListItem, TableAlign, plain_text};

/// Parse Markdown into the presentation-independent document IR.
#[must_use]
pub fn parse(markdown: &str) -> Document {
    let arena = Arena::new();
    let mut options = Options::default();
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.autolink = true;
    options.extension.tasklist = true;
    options.extension.footnotes = true;
    options.extension.description_lists = true;
    options.extension.alerts = true;
    options.extension.front_matter_delimiter = Some("---".to_string());

    let root = parse_document(&arena, markdown, &options);
    Document {
        blocks: parse_blocks(root),
    }
}

fn parse_blocks<'a>(parent: &'a AstNode<'a>) -> Vec<Block> {
    let mut blocks = Vec::new();
    for child in parent.children() {
        if matches!(child.data.borrow().value, NodeValue::DescriptionList) {
            blocks.extend(parse_blocks(child));
            continue;
        }
        if matches!(child.data.borrow().value, NodeValue::Paragraph) {
            blocks.extend(parse_paragraph(child));
            continue;
        }
        if let Some(block) = parse_block(child) {
            blocks.push(block);
        }
    }
    blocks
}

fn parse_paragraph<'a>(node: &'a AstNode<'a>) -> Vec<Block> {
    let inlines = parse_inlines(node);
    if let Some(images) = standalone_images(&inlines) {
        return images;
    }
    vec![Block::Paragraph { inlines }]
}

/// Treat a paragraph made only of images (or links wrapping images) as
/// block-level images, so README badges and logo rows render as graphics.
fn standalone_images(inlines: &[Inline]) -> Option<Vec<Block>> {
    let mut images = Vec::new();
    for inline in inlines {
        match inline {
            Inline::Image { alt, src, title } => images.push(Block::Image {
                alt: alt.clone(),
                src: src.clone(),
                title: title.clone(),
            }),
            Inline::Link { children, .. } => {
                let mut meaningful = children.iter().filter(|child| !is_blank_inline(child));
                let first = meaningful.next()?;
                if meaningful.next().is_some() {
                    return None;
                }
                if let Inline::Image { alt, src, title } = first {
                    images.push(Block::Image {
                        alt: alt.clone(),
                        src: src.clone(),
                        title: title.clone(),
                    });
                } else {
                    return None;
                }
            }
            Inline::Text(text) if text.trim().is_empty() => {}
            Inline::SoftBreak | Inline::LineBreak => {}
            _ => return None,
        }
    }
    (!images.is_empty()).then_some(images)
}

fn is_blank_inline(inline: &Inline) -> bool {
    matches!(inline, Inline::SoftBreak | Inline::LineBreak)
        || matches!(inline, Inline::Text(text) if text.trim().is_empty())
}

fn parse_block<'a>(node: &'a AstNode<'a>) -> Option<Block> {
    let value = node.data.borrow().value.clone();
    match value {
        NodeValue::Paragraph => {
            let inlines = parse_inlines(node);
            if let [Inline::Image { alt, src, title }] = inlines.as_slice() {
                return Some(Block::Image {
                    alt: alt.clone(),
                    src: src.clone(),
                    title: title.clone(),
                });
            }
            Some(Block::Paragraph { inlines })
        }
        NodeValue::Heading(heading) => Some(Block::Heading {
            level: heading.level.clamp(1, 6),
            inlines: parse_inlines(node),
        }),
        NodeValue::List(list) => Some(Block::List {
            ordered: list.list_type == ListType::Ordered,
            start: list.start.max(1),
            items: node.children().map(parse_list_item).collect(),
        }),
        NodeValue::BlockQuote | NodeValue::MultilineBlockQuote(_) => Some(Block::Quote {
            blocks: parse_blocks(node),
        }),
        NodeValue::Alert(alert) => Some(Block::Callout {
            kind: callout_kind(alert.alert_type),
            title: alert
                .title
                .clone()
                .unwrap_or_else(|| alert.alert_type.default_title().to_string()),
            blocks: parse_blocks(node),
        }),
        NodeValue::CodeBlock(code) => {
            let language = code
                .info
                .split_whitespace()
                .next()
                .filter(|language| !language.is_empty())
                .map(ToString::to_string);
            let literal = code.literal.trim_end_matches('\n').to_string();
            if language
                .as_deref()
                .is_some_and(|language| language.eq_ignore_ascii_case("mermaid"))
            {
                Some(Block::Mermaid { code: literal })
            } else {
                Some(Block::Code {
                    language,
                    code: literal,
                })
            }
        }
        NodeValue::Table(table) => Some(parse_table(node, &table.alignments)),
        NodeValue::ThematicBreak => Some(Block::Rule),
        NodeValue::Image(link) => {
            let alt = plain_text(&parse_inlines(node));
            Some(Block::Image {
                alt,
                src: link.url.clone(),
                title: link.title.clone(),
            })
        }
        NodeValue::HtmlBlock(html) => Some(Block::Paragraph {
            inlines: vec![Inline::Text(html.literal.clone())],
        }),
        NodeValue::FootnoteDefinition(definition) => Some(Block::FootnoteDefinition {
            label: definition.name.clone(),
            blocks: parse_blocks(node),
        }),
        NodeValue::DescriptionTerm => Some(Block::Paragraph {
            inlines: parse_inlines(node),
        }),
        NodeValue::DescriptionDetails => {
            let mut inlines = vec![Inline::Text(": ".to_string())];
            inlines.extend(parse_inlines(node));
            Some(Block::Paragraph { inlines })
        }
        NodeValue::DescriptionItem(_) | NodeValue::Item(_) | NodeValue::TaskItem(_) => {
            let blocks = parse_blocks(node);
            (!blocks.is_empty()).then_some(Block::Quote { blocks })
        }
        _ => None,
    }
}

fn parse_list_item<'a>(item: &'a AstNode<'a>) -> ListItem {
    let checked = match item.data.borrow().value {
        NodeValue::TaskItem(task) => Some(task.symbol.is_some()),
        _ => None,
    };
    ListItem {
        checked,
        blocks: parse_blocks(item),
    }
}

fn parse_table<'a>(node: &'a AstNode<'a>, alignments: &[TableAlignment]) -> Block {
    let mut rows: Vec<Vec<Vec<Inline>>> = node
        .children()
        .map(|row| row.children().map(parse_inlines).collect())
        .collect();
    let header = if rows.is_empty() {
        Vec::new()
    } else {
        rows.remove(0)
    };
    Block::Table {
        alignments: alignments.iter().copied().map(table_align).collect(),
        header,
        rows,
    }
}

fn parse_inlines<'a>(parent: &'a AstNode<'a>) -> Vec<Inline> {
    let mut inlines = Vec::new();
    for child in parent.children() {
        parse_inline(child, &mut inlines);
    }
    inlines
}

fn parse_inline<'a>(node: &'a AstNode<'a>, out: &mut Vec<Inline>) {
    let value = node.data.borrow().value.clone();
    match value {
        NodeValue::Text(text) => out.push(Inline::Text(text.to_string())),
        NodeValue::SoftBreak => out.push(Inline::SoftBreak),
        NodeValue::LineBreak => out.push(Inline::LineBreak),
        NodeValue::Code(code) => out.push(Inline::Code(code.literal.clone())),
        NodeValue::HtmlInline(html) => out.push(Inline::Text(html)),
        NodeValue::Strong => out.push(Inline::Strong(parse_inlines(node))),
        NodeValue::Emph => out.push(Inline::Emph(parse_inlines(node))),
        NodeValue::Strikethrough => out.push(Inline::Strike(parse_inlines(node))),
        NodeValue::Link(link) => out.push(Inline::Link {
            url: link.url.clone(),
            children: parse_inlines(node),
        }),
        NodeValue::Image(link) => out.push(Inline::Image {
            alt: plain_text(&parse_inlines(node)),
            src: link.url.clone(),
            title: link.title.clone(),
        }),
        NodeValue::FootnoteReference(reference) => {
            out.push(Inline::FootnoteRef(reference.name.clone()));
        }
        NodeValue::Math(math) => out.push(Inline::Math(math.literal.clone())),
        NodeValue::Raw(text) => out.push(Inline::Text(text)),
        _ => {
            let children = parse_inlines(node);
            if !children.is_empty() {
                out.extend(children);
            }
        }
    }
}

fn table_align(alignment: TableAlignment) -> TableAlign {
    match alignment {
        TableAlignment::None => TableAlign::None,
        TableAlignment::Left => TableAlign::Left,
        TableAlignment::Center => TableAlign::Center,
        TableAlignment::Right => TableAlign::Right,
    }
}

fn callout_kind(kind: AlertType) -> CalloutKind {
    match kind {
        AlertType::Note => CalloutKind::Note,
        AlertType::Tip => CalloutKind::Tip,
        AlertType::Important => CalloutKind::Important,
        AlertType::Warning => CalloutKind::Warning,
        AlertType::Caution => CalloutKind::Caution,
    }
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::doc::model::{Block, CalloutKind, Inline};

    #[test]
    fn parses_heading_and_inline_formatting() {
        let document = parse("# Title\n\n**bold** and *italic* with [link](https://example.com)\n");
        assert!(matches!(
            document.blocks[0],
            Block::Heading { level: 1, .. }
        ));
        let Block::Paragraph { inlines } = &document.blocks[1] else {
            panic!("expected paragraph");
        };
        assert!(
            inlines
                .iter()
                .any(|inline| matches!(inline, Inline::Strong(_)))
        );
        assert!(
            inlines
                .iter()
                .any(|inline| matches!(inline, Inline::Link { .. }))
        );
    }

    #[test]
    fn lifts_standalone_images_and_badge_links_to_blocks() {
        let markdown = "![A](a.png)\n\n[![B](b.svg)](https://example.com)\n\n[![C](c.svg)](x) [![D](d.svg)](y)\n\nText ![E](e.png)\n";
        let document = parse(markdown);
        assert!(document.blocks.len() >= 5);
        assert!(matches!(document.blocks[0], Block::Image { .. }));
        assert!(matches!(document.blocks[1], Block::Image { .. }));
        assert!(matches!(document.blocks[2], Block::Image { .. }));
        assert!(matches!(document.blocks[3], Block::Image { .. }));
        assert!(matches!(document.blocks[4], Block::Paragraph { .. }));
    }

    #[test]
    fn parses_mermaid_fences() {
        let document = parse("```mermaid\ngraph TD; A-->B;\n```\n");
        assert!(matches!(
            document.blocks.first(),
            Some(Block::Mermaid { .. })
        ));
    }

    #[test]
    fn parses_task_lists() {
        let document = parse("- [x] done\n- [ ] todo\n");
        let Block::List { items, .. } = &document.blocks[0] else {
            panic!("expected list");
        };
        assert_eq!(items[0].checked, Some(true));
        assert_eq!(items[1].checked, Some(false));
    }

    #[test]
    fn parses_callouts_tables_and_footnotes() {
        let markdown = "> [!NOTE]\n> Useful.\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nText[^1]\n\n[^1]: Footnote.\n";
        let document = parse(markdown);
        assert!(document.blocks.iter().any(|block| matches!(
            block,
            Block::Callout {
                kind: CalloutKind::Note,
                ..
            }
        )));
        assert!(
            document
                .blocks
                .iter()
                .any(|block| matches!(block, Block::Table { .. }))
        );
        assert!(
            document
                .blocks
                .iter()
                .any(|block| matches!(block, Block::FootnoteDefinition { .. }))
        );
    }
}
