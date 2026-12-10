use std::{
    io::{self, IsTerminal, Write},
    path::Path,
    time::Duration,
};

use anyhow::{Context, Result};
use clap::{CommandFactory, Parser};

use crate::{
    cli::Cli,
    config::{self, Config},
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

    if let Some(crate::cli::Command::Config { command }) = cli.command.as_ref() {
        return config::run_command(command, &cli);
    }

    let Some(input) = source::read_document(&cli)? else {
        print_help()?;
        return Ok(());
    };

    let config = match Config::load(
        cli.config.as_deref(),
        input.path.as_deref(),
        cli.no_project_config,
    ) {
        Ok(config) => config.with_cli(&cli),
        Err(error) => {
            eprintln!("mdr: config: {error:#}; using defaults");
            Config::default().with_cli(&cli)
        }
    };
    for warning in &config.warnings {
        eprintln!("mdr: config: {warning}");
    }

    match source::choose_mode(&cli)? {
        Mode::Tui => {
            let document = doc::parse(&input.text);
            let theme = Theme::resolve(config.render.theme);
            let text_sizing = config.text_sizing_enabled();
            let graphics = config.images.enabled && kitty::probe::detect().graphics;
            let base_dir = input.path.as_deref().and_then(Path::parent);
            let cache_dir = config.cache_dir.clone().or_else(image::default_cache_dir);
            let remote_config = image::RemoteConfig {
                enabled: config.images.remote,
                allow_http: config.images.allow_http,
                allow_private_network: std::env::var_os("MDR_ALLOW_PRIVATE_NETWORK").is_some(),
                timeout: Duration::from_secs(config.images.timeout_seconds),
                max_bytes: config.images.max_bytes,
                max_pixels: config.images.max_pixels,
                cache_dir: cache_dir.clone(),
                cache_max_bytes: config.images.cache_mb.saturating_mul(1024 * 1024),
            };
            let mermaid_command = if graphics && config.images.enabled {
                let env_command = std::env::var("MDR_MERMAID_CMD").ok();
                image::mermaid::resolve_command(
                    config.mermaid.mode,
                    &config.mermaid.cmd,
                    env_command.as_deref(),
                )
            } else {
                None
            };
            let mermaid_options = image::MermaidOptions {
                command: mermaid_command,
                cache_dir,
                cache_max_bytes: config.images.cache_mb.saturating_mul(1024 * 1024),
                timeout: Duration::from_secs(20),
                dark: theme.dark,
                max_pixels: config.images.max_pixels,
            };
            let prepared = image::prepare(
                &document,
                base_dir,
                graphics,
                &remote_config,
                &mermaid_options,
            );
            let max_image_rows = usize::from(config.images.max_image_height).max(1);
            let reader_options = ui::ReaderOptions {
                name: input.name.clone(),
                text: input.text.clone(),
                path: input.path.clone(),
                base_dir: base_dir.map(Path::to_path_buf),
                width_cap: config.render.width,
                images_enabled: config.images.enabled,
                graphics,
                max_image_rows,
                text_sizing,
                sidebar: config.ui.sidebar,
                sidebar_width: config.ui.sidebar_width,
                sidebar_min_columns: config.ui.sidebar_min_columns,
                watch: config.reader.watch,
                watch_debounce: config.reader.watch_debounce(),
                watch_poll: config.reader.watch_poll(),
                remote: remote_config,
                mermaid: mermaid_options,
            };
            match ui::run_tui(document, prepared, reader_options, &theme) {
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
            pending: None,
            mermaid: None,
            max_image_rows: usize::from(config.images.max_image_height).max(1),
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
