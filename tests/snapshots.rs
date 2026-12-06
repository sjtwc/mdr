#![allow(clippy::unwrap_used)]

use mdr_cli::{
    doc::parse,
    layout::{LayoutOptions, layout},
    render::paint,
    theme::Theme,
};

const SAMPLE: &str = r#"# M1 Snapshot

A paragraph with **bold**, *italic*, `inline code`, and a [link](https://example.com/very/long/path/that/wraps).

> A quoted line that is long enough to wrap across the article width.

> [!NOTE]
> A callout with useful information.

## Lists

- First item with a long line that should wrap correctly within the available width.
- [x] Done task
- [ ] Pending task

1. Ordered one
2. Ordered two

## Table

| Name | Description | Value |
| :--- | :---: | ---: |
| alpha | A longer description that wraps inside the cell | 42 |
| beta | Short | 7 |

## Code

```rust
fn main() {
    let message = "a very long string that should wrap inside the code box without breaking the layout";
    println!("{message}");
}
```

---

Footnote here.[^one]

[^one]: The footnote definition.
"#;

const LAYOUT_SAMPLE: &str = r#"# Layout

| Feature | Example | Value |
| :--- | :---: | ---: |
| **bold** | [`code`](https://example.com) | 42 |
| *italic* | plain | 7 |

> Outer quote with **bold** text.
>
> > [!TIP]
> > Inner callout with `code`.
>
> Back to the quote.

> [!NOTE]
> Outer callout.
>
> > [!WARNING]
> > Nested callout with a longer line that wraps inside the available width.
"#;

fn render(theme: &Theme, styled: bool, text_sizing: bool, width: usize) -> String {
    render_text(SAMPLE, theme, styled, text_sizing, width)
}

fn render_text(text: &str, theme: &Theme, styled: bool, text_sizing: bool, width: usize) -> String {
    let document = parse(text);
    let laid_out = layout(
        &document,
        &LayoutOptions {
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
            styled,
            theme,
        },
    );
    let output = paint::stream(&laid_out, theme, styled, text_sizing, 0);
    output.replace('\x1b', "\\e").replace('\x07', "\\a")
}

#[test]
fn m1_light_plain() {
    let theme = Theme::light();
    insta::assert_snapshot!("m1_light_plain", render(&theme, false, false, 72));
}

#[test]
fn m1_dark_styled() {
    let theme = Theme::dark();
    insta::assert_snapshot!("m1_dark_styled", render(&theme, true, false, 72));
}

#[test]
fn m1_dark_text_sizing() {
    let theme = Theme::dark();
    insta::assert_snapshot!("m1_dark_text_sizing", render(&theme, true, true, 72));
}

#[test]
fn m1_narrow_plain() {
    let theme = Theme::light();
    insta::assert_snapshot!("m1_narrow_plain", render(&theme, false, false, 40));
}

#[test]
fn m8_styled_table_and_nesting() {
    let theme = Theme::dark();
    insta::assert_snapshot!(
        "m8_styled_table_and_nesting",
        render_text(LAYOUT_SAMPLE, &theme, true, false, 60)
    );
}

#[test]
fn m8_nested_plain() {
    let theme = Theme::light();
    insta::assert_snapshot!(
        "m8_nested_plain",
        render_text(LAYOUT_SAMPLE, &theme, false, false, 60)
    );
}
