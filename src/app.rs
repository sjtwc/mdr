use std::io::{self, Write};

use anyhow::{Context, Result};
use clap::{CommandFactory, Parser};

use crate::{
    cli::Cli,
    config::Config,
    render::{self, RenderOptions},
    source::{self, DocumentInput, Mode},
    term, ui,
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
        Mode::Tui => match ui::run_tui(
            &input.text,
            &input.name,
            config.render.width,
            config.images.enabled,
        ) {
            Ok(()) => Ok(()),
            Err(error) if !cli.tui => {
                eprintln!("mdr: TUI unavailable: {error:#}; falling back to plain text");
                write_stream(&input, &config, false)
            }
            Err(error) => Err(error).context("failed to start the reader"),
        },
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
    let rendered = render::render_document(
        &input.text,
        RenderOptions {
            width: usize::from(config.render.width),
            styled,
            images_enabled: config.images.enabled,
        },
    );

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
