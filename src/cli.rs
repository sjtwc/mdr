use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::options::{MermaidMode, SidebarMode, TextSizingMode, ThemeChoice};

/// A fast, native Markdown reader for Kitty-compatible terminals.
#[derive(Debug, Parser)]
#[command(
    name = "mdr",
    version,
    about,
    long_about = None,
    args_conflicts_with_subcommands = true
)]
pub struct Cli {
    /// Markdown file, or '-' for stdin.
    #[arg(value_name = "FILE")]
    pub file: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Command>,

    /// Write the rendered document to stdout instead of opening the reader.
    #[arg(short = 'p', long, conflicts_with = "tui")]
    pub print: bool,

    /// Force the full-screen reader.
    #[arg(long, conflicts_with = "print")]
    pub tui: bool,

    /// Emit ANSI/OSC sequences even when stdout is not a TTY.
    #[arg(long)]
    pub force_ansi: bool,

    /// Disable network fetches.
    #[arg(long)]
    pub offline: bool,

    /// Permit plain HTTP image URLs.
    #[arg(long)]
    pub allow_http: bool,

    /// Mermaid rendering policy.
    #[arg(long, value_enum)]
    pub mermaid: Option<MermaidMode>,

    /// Color theme.
    #[arg(long, value_enum)]
    pub theme: Option<ThemeChoice>,

    /// OSC 66 heading scaling policy.
    #[arg(long, value_enum)]
    pub text_sizing: Option<TextSizingMode>,

    /// Article width cap in terminal cells.
    #[arg(long, value_name = "N")]
    pub width: Option<u16>,

    /// Sidebar visibility policy.
    #[arg(long, value_enum)]
    pub sidebar: Option<SidebarMode>,

    /// Sidebar width in terminal cells.
    #[arg(long, value_name = "N")]
    pub sidebar_width: Option<u16>,

    /// Disable images and show captions only.
    #[arg(long)]
    pub no_images: bool,

    /// Watch the file for changes.
    #[arg(long, conflicts_with = "no_watch")]
    pub watch: bool,

    /// Disable file watching.
    #[arg(long)]
    pub no_watch: bool,

    /// Config file path.
    #[arg(long, value_name = "PATH", global = true)]
    pub config: Option<PathBuf>,

    /// Ignore project .mdr.toml files.
    #[arg(long, global = true)]
    pub no_project_config: bool,

    /// Disable color output.
    #[arg(long)]
    pub no_color: bool,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Inspect and manage configuration.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Print the user config path.
    Path,
    /// Print the effective configuration.
    Show {
        /// Document path used to discover a project .mdr.toml.
        #[arg(long, value_name = "FILE")]
        file: Option<PathBuf>,
    },
    /// Validate configuration and report warnings.
    Validate {
        /// Document path used to discover a project .mdr.toml.
        #[arg(long, value_name = "FILE")]
        file: Option<PathBuf>,
    },
    /// Write a commented default config.
    Init {
        #[arg(long)]
        force: bool,
    },
}
