use std::{
    io::{self, IsTerminal, Write},
    path::Path,
};

use anyhow::{Context, Result};
use clap::{CommandFactory, Parser};

use crate::{
    cli::Cli,
    config::Config,
    doc, image, kitty,
    layout::{self, LayoutOptions},
    render::paint,
    source::{self, DocumentInput, Mode},
    term,
    theme::Theme,
    ui,
};

/// Parse arguments and run the selected presentation mode.
pub fn run() -> Result<()> {
    let cli = Cli::parse();
    term::install_panic_hook();

    let Some(input) = source::read_document(&cli)? else {
        print_help()?;
        return Ok(());
    };

    let config = match Config::load(cli.config.as_deref()) {
        Ok(config) => config.with_cli(&cli),
        Err(error) => {
            eprintln!("mdr: config: {error:#}; using defaults");
            Config::default().with_cli(&cli)
        }
    };

    match source::choose_mode(&cli)? {
        Mode::Tui => {
            let document = doc::parse(&input.text);
            let theme = Theme::resolve(config.render.theme);
            let text_sizing = config.text_sizing_enabled();
            let graphics = config.images.enabled && kitty::probe::detect().graphics;
            let base_dir = input.path.as_deref().and_then(Path::parent);
            let images = image::prepare(&document, base_dir, graphics);
            match ui::run_tui(
                &document,
                &images,
                &input.name,
                config.render.width,
                config.images.enabled,
                graphics,
                &theme,
                text_sizing,
            ) {
                Ok(()) => Ok(()),
                Err(error) if !cli.tui => {
                    eprintln!("mdr: TUI unavailable: {error:#}; falling back to plain text");
                    write_stream(&input, &config, false)
                }
                Err(error) => Err(error).context("failed to start the reader"),
            }
        }
        Mode::StyledStream => write_stream(&input, &config, true),
        Mode::PlainStream => write_stream(&input, &config, false),
    }
}

fn print_help() -> Result<()> {
    let mut command = Cli::command();
    command.print_help().context("failed to print help")?;
    println!();
    Ok(())
}

fn write_stream(input: &DocumentInput, config: &Config, styled: bool) -> Result<()> {
    let document = doc::parse(&input.text);
    let theme = Theme::resolve(config.render.theme);
    let text_sizing = styled && config.text_sizing_enabled();
    let (width, margin) = stream_geometry(config, styled);
    let rendered_document = layout::layout(
        &document,
        &LayoutOptions {
            width,
            text_sizing,
            images_enabled: config.images.enabled,
            graphics: false,
            images: None,
            cell_width: image::CELL_WIDTH,
            cell_height: image::CELL_HEIGHT,
            styled,
            theme: &theme,
        },
    );
    let rendered = paint::stream(&rendered_document, &theme, styled, text_sizing, margin);

    let stdout = io::stdout();
    let mut handle = stdout.lock();
    match handle.write_all(rendered.as_bytes()) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
        Err(error) => return Err(error).context("failed to write output"),
    }

    match handle.flush() {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(error).context("failed to flush output"),
    }
}

/// Article width and left margin for stream output.
///
/// On a TTY, clamp the article to the terminal and center it. Piped output keeps
/// the configured cap and no margin.
fn stream_geometry(config: &Config, styled: bool) -> (usize, usize) {
    let configured = usize::from(config.render.width);
    if !styled || !io::stdout().is_terminal() {
        return (configured, 0);
    }

    match crossterm::terminal::size() {
        Ok((columns, _)) => {
            let columns = usize::from(columns);
            let width = configured.min(columns.saturating_sub(2)).max(10);
            let margin = columns.saturating_sub(width) / 2;
            (width, margin)
        }
        Err(_) => (configured, 0),
    }
}
