use crate::{
    layout::{Line, LineKind, RenderDoc, Span},
    theme::Theme,
};

/// Paint a laid-out document for stdout.
///
/// `margin` indents non-blank lines so a capped article looks centered in a
/// wider terminal. Piped output passes zero.
#[must_use]
pub fn stream(
    document: &RenderDoc,
    theme: &Theme,
    styled: bool,
    text_sizing: bool,
    margin: usize,
) -> String {
    let mut output = String::new();
    for line in &document.lines {
        if margin > 0 && !line.is_blank() {
            output.push_str(&" ".repeat(margin));
        }
        output.push_str(&paint_line(line, theme, styled, text_sizing, true));
        output.push('\n');
    }
    output
}

/// Paint one line. `plain_heading_prefix` adds `#` markers only in plain mode.
#[must_use]
pub fn paint_line(
    line: &Line,
    theme: &Theme,
    styled: bool,
    text_sizing: bool,
    plain_heading_prefix: bool,
) -> String {
    if line.spans.is_empty() {
        return String::new();
    }

    if !styled {
        let mut output = String::new();
        if plain_heading_prefix {
            if let LineKind::Heading(level) = line.kind {
                output.push_str(&"#".repeat(usize::from(level)));
                output.push(' ');
            }
        }
        for span in &line.spans {
            output.push_str(&span.text);
        }
        return output;
    }

    if text_sizing && line.scale > 1 {
        let style = line
            .spans
            .first()
            .map(|span| span.style)
            .unwrap_or_default();
        let mut output = String::from("\x1b[1m");
        if let Some(fg) = style.fg {
            output.push_str(&fg.fg());
        }
        output.push_str("\x1b]66;s=");
        output.push_str(&line.scale.to_string());
        output.push(';');
        output.push_str(&line.plain_text());
        output.push('\x07');
        output.push_str("\x1b[0m");
        return output;
    }

    paint_spans(&line.spans, theme)
}

fn paint_spans(spans: &[Span], _theme: &Theme) -> String {
    let mut output = String::new();
    for span in spans {
        output.push_str("\x1b[0m");
        if let Some(fg) = span.style.fg {
            output.push_str(&fg.fg());
        }
        if let Some(bg) = span.style.bg {
            output.push_str(&bg.bg());
        }
        if span.style.bold {
            output.push_str("\x1b[1m");
        }
        if span.style.italic {
            output.push_str("\x1b[3m");
        }
        if span.style.underline {
            output.push_str("\x1b[4m");
        }
        if span.style.dim {
            output.push_str("\x1b[2m");
        }
        if span.style.strike {
            output.push_str("\x1b[9m");
        }
        if let Some(link) = &span.link {
            output.push_str("\x1b]8;;");
            output.push_str(link);
            output.push_str("\x1b\\");
        }
        output.push_str(&span.text);
        if span.link.is_some() {
            output.push_str("\x1b]8;;\x1b\\");
        }
    }
    output.push_str("\x1b[0m");
    output
}

#[cfg(test)]
mod tests {
    use super::{paint_line, stream};
    use crate::{
        doc::parse,
        layout::{LayoutOptions, layout},
        theme::Theme,
    };

    fn rendered(styled: bool, text_sizing: bool) -> String {
        let document = parse("# Title\n\n**bold** [link](https://example.com)\n");
        let theme = Theme::dark();
        let document = layout(
            &document,
            &LayoutOptions {
                width: 60,
                text_sizing,
                images_enabled: true,
                graphics: false,
                images: None,
                pending: None,
                mermaid: None,
                max_image_rows: 30,
                cell_width: 8,
                cell_height: 17,
                styled,
                theme: &theme,
            },
        );
        stream(&document, &theme, styled, text_sizing, 0)
    }

    #[test]
    fn plain_stream_has_no_escapes() {
        let output = rendered(false, false);
        assert!(output.contains("# Title"));
        assert!(output.contains("https://example.com"));
        assert!(!output.contains('\x1b'));
    }

    #[test]
    fn styled_stream_has_ansi_and_links() {
        let output = rendered(true, false);
        assert!(output.contains("\x1b[1m"));
        assert!(output.contains("\x1b]8;;https://example.com"));
    }

    #[test]
    fn text_sizing_stream_has_osc66() {
        let output = rendered(true, true);
        assert!(output.contains("\x1b]66;s=3;Title\x07"));
    }

    #[test]
    fn plain_line_does_not_emit_heading_marker_when_disabled() {
        let document = parse("# Title\n");
        let theme = Theme::dark();
        let rendered_doc = layout(
            &document,
            &LayoutOptions {
                width: 40,
                text_sizing: false,
                images_enabled: true,
                graphics: false,
                images: None,
                pending: None,
                mermaid: None,
                max_image_rows: 30,
                cell_width: 8,
                cell_height: 17,
                styled: false,
                theme: &theme,
            },
        );
        let line = rendered_doc
            .lines
            .iter()
            .find(|line| matches!(line.kind, crate::layout::LineKind::Heading(1)))
            .expect("heading");
        let text = paint_line(line, &theme, false, false, false);
        assert_eq!(text, "Title");
    }
}
