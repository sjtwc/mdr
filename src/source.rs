use std::{
    fs,
    io::{self, IsTerminal, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};

use crate::cli::Cli;

/// How the document will be presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Tui,
    StyledStream,
    PlainStream,
}

/// The document source after reading.
#[derive(Debug)]
pub struct DocumentInput {
    pub text: String,
    pub name: String,
    pub path: Option<PathBuf>,
}

/// Read a file, stdin, or `-`, or return `None` when the user should see help.
pub fn read_document(cli: &Cli) -> Result<Option<DocumentInput>> {
    match cli.file.as_deref() {
        Some(path) if path == Path::new("-") => read_stdin(),
        Some(path) => {
            let text = fs::read_to_string(path)
                .with_context(|| format!("failed to read {}", path.display()))?;
            Ok(Some(DocumentInput {
                text,
                name: path.display().to_string(),
                path: Some(path.to_path_buf()),
            }))
        }
        None if io::stdin().is_terminal() => Ok(None),
        None => read_stdin(),
    }
}

fn read_stdin() -> Result<Option<DocumentInput>> {
    let mut text = String::new();
    io::stdin()
        .read_to_string(&mut text)
        .context("failed to read stdin")?;
    Ok(Some(DocumentInput {
        text,
        name: "<stdin>".to_string(),
        path: None,
    }))
}

/// Choose the presentation mode from TTY state and flags.
pub fn choose_mode(cli: &Cli) -> Result<Mode> {
    let stdout_tty = io::stdout().is_terminal();
    let no_color = cli.no_color || std::env::var_os("NO_COLOR").is_some();

    if cli.print {
        let styled = !no_color && (stdout_tty || cli.force_ansi);
        return Ok(if styled {
            Mode::StyledStream
        } else {
            Mode::PlainStream
        });
    }

    if cli.tui {
        if !stdout_tty {
            bail!("--tui requires stdout to be a terminal");
        }
        return Ok(Mode::Tui);
    }

    if stdout_tty {
        return Ok(Mode::Tui);
    }

    if cli.force_ansi && !no_color {
        return Ok(Mode::StyledStream);
    }

    Ok(Mode::PlainStream)
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{Mode, choose_mode};
    use crate::cli::Cli;

    #[test]
    fn tui_requires_a_stdout_terminal() {
        let cli = Cli::parse_from(["mdr", "--tui"]);
        let result = choose_mode(&cli);
        assert!(result.is_err());
    }

    #[test]
    fn print_pipe_defaults_to_plain() {
        let cli = Cli::parse_from(["mdr", "--print"]);
        let mode = choose_mode(&cli).unwrap_or_else(|error| panic!("mode: {error}"));
        assert_eq!(mode, Mode::PlainStream);
    }
}
