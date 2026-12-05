//! Lightweight parse + layout + paint benchmark.
//!
//! Run with `cargo bench --bench render` (or `just bench`). The document is
//! generated on the fly and is roughly 200 KB, matching the v1 startup target.

use std::{
    hint::black_box,
    time::{Duration, Instant},
};

use mdr_cli::{
    doc, image,
    layout::{self, LayoutOptions},
    render::paint,
    theme::Theme,
};

const TARGET_BYTES: usize = 200 * 1024;
const ITERATIONS: usize = 9;

#[derive(Debug, Clone, Copy)]
struct Timing {
    parse: Duration,
    layout: Duration,
    paint: Duration,
    total: Duration,
}

fn document_text() -> String {
    let mut text = String::with_capacity(TARGET_BYTES + 512);
    let mut index = 0;
    while text.len() < TARGET_BYTES {
        text.push_str(&format!(
            "# Section {index}\n\n\
             Paragraph {index} has **bold**, *italic*, `inline code`, and a \
             [link](https://example.com/{index}).\n\n\
             - first item\n\
             - second item with `code`\n\n\
             ```rust\n\
             fn main() {{\n    println!(\"section {index}\");\n}}\n\
             ```\n\n\
             | Name | Value |\n\
             | --- | ---: |\n\
             | alpha | {index} |\n\
             | beta | {} |\n\n",
            index * 2
        ));
        index += 1;
    }
    text
}

fn render(text: &str, theme: &Theme, styled: bool) -> Timing {
    let started = Instant::now();
    let document = doc::parse(black_box(text));
    let parse = started.elapsed();

    let started = Instant::now();
    let rendered = layout::layout(
        &document,
        &LayoutOptions {
            width: 80,
            text_sizing: false,
            images_enabled: true,
            graphics: false,
            images: None,
            pending: None,
            mermaid: None,
            max_image_rows: 30,
            cell_width: image::CELL_WIDTH,
            cell_height: image::CELL_HEIGHT,
            styled,
            theme,
        },
    );
    let layout = started.elapsed();

    let started = Instant::now();
    let painted = paint::stream(&rendered, theme, styled, false, 0);
    let paint = started.elapsed();
    black_box(painted.len());

    Timing {
        parse,
        layout,
        paint,
        total: parse + layout + paint,
    }
}

fn measure(mut run: impl FnMut() -> Timing) -> Vec<Timing> {
    (0..ITERATIONS).map(|_| run()).collect()
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn report(label: &str, timings: &mut [Timing]) {
    timings.sort_unstable_by_key(|timing| timing.total);
    let Some(median) = timings.get(timings.len() / 2).copied() else {
        return;
    };
    let best = timings.first().copied().unwrap_or(median);
    println!(
        "{label:>6}: total {:>6.2} ms (best {:>6.2})  parse {:>6.2}  layout {:>6.2}  paint {:>6.2}",
        millis(median.total),
        millis(best.total),
        millis(median.parse),
        millis(median.layout),
        millis(median.paint),
    );
}

fn main() {
    let text = document_text();
    let theme = Theme::dark();
    println!(
        "document: {:.1} KB, {} sections",
        text.len() as f64 / 1024.0,
        text.matches("# Section").count()
    );

    // Warm caches (including the process-wide syntect data) before timing.
    let _ = render(&text, &theme, true);
    let _ = render(&text, &theme, false);

    report("styled", &mut measure(|| render(&text, &theme, true)));
    report("plain", &mut measure(|| render(&text, &theme, false)));
}
