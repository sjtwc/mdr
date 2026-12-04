use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::{
    cli::Cli,
    options::{MermaidMode, TextSizingMode, ThemeChoice},
};

const DEFAULT_WIDTH: u16 = 100;
const MIN_WIDTH: u16 = 20;
const MAX_WIDTH: u16 = 240;

/// Effective runtime configuration.
#[derive(Debug, Clone)]
pub struct Config {
    pub render: RenderConfig,
    pub images: ImagesConfig,
    pub mermaid: MermaidConfig,
    #[allow(dead_code)] // Consumed by the watch milestone.
    pub watch: bool,
    pub no_color: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RenderConfig {
    pub width: u16,
    pub theme: ThemeChoice,
    pub text_sizing: TextSizingMode,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            theme: ThemeChoice::Auto,
            text_sizing: TextSizingMode::Auto,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ImagesConfig {
    pub enabled: bool,
    pub remote: bool,
    pub allow_http: bool,
    pub timeout_seconds: u64,
    pub max_bytes: u64,
    pub max_pixels: u64,
    pub cache_mb: u64,
    pub max_image_height: u16,
}

impl Default for ImagesConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            remote: true,
            allow_http: false,
            timeout_seconds: 10,
            max_bytes: 10 * 1024 * 1024,
            max_pixels: 64 * 1024 * 1024,
            cache_mb: 256,
            max_image_height: 30,
        }
    }
}

#[allow(dead_code)] // Consumed by the Mermaid milestone.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct MermaidConfig {
    pub mode: MermaidMode,
    pub cmd: String,
}

impl Default for MermaidConfig {
    fn default() -> Self {
        Self {
            mode: MermaidMode::Auto,
            cmd: String::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct FileConfig {
    render: RenderConfig,
    images: ImagesConfig,
    mermaid: MermaidConfig,
    watch: bool,
}

impl Default for FileConfig {
    fn default() -> Self {
        Self {
            render: RenderConfig::default(),
            images: ImagesConfig::default(),
            mermaid: MermaidConfig::default(),
            watch: true,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            render: RenderConfig::default(),
            images: ImagesConfig::default(),
            mermaid: MermaidConfig::default(),
            watch: true,
            no_color: false,
        }
    }
}

impl Config {
    /// Load configuration from an explicit path, `MDR_CONFIG`, or the XDG default.
    ///
    /// A missing file is not an error: built-in defaults are used.
    pub fn load(explicit: Option<&Path>) -> Result<Self> {
        let configured = explicit.map(Path::to_path_buf);
        let path = configured
            .or_else(|| env::var_os("MDR_CONFIG").map(PathBuf::from))
            .or_else(default_path);

        let Some(path) = path else {
            return Ok(Self::default());
        };
        if !path.exists() {
            return Ok(Self::default());
        }

        let text = fs::read_to_string(&path)
            .with_context(|| format!("failed to read config {}", path.display()))?;
        let file: FileConfig = toml::from_str(&text)
            .with_context(|| format!("failed to parse config {}", path.display()))?;

        Ok(Self {
            render: file.render,
            images: file.images,
            mermaid: file.mermaid,
            watch: file.watch,
            no_color: false,
        })
    }

    /// Apply command-line overrides on top of file/default configuration.
    #[must_use]
    pub fn with_cli(mut self, cli: &Cli) -> Self {
        if let Some(width) = cli.width {
            self.render.width = width.clamp(MIN_WIDTH, MAX_WIDTH);
        }
        if let Some(theme) = cli.theme {
            self.render.theme = theme;
        }
        if let Some(text_sizing) = cli.text_sizing {
            self.render.text_sizing = text_sizing;
        }
        if cli.offline {
            self.images.remote = false;
        }
        if cli.allow_http {
            self.images.allow_http = true;
        }
        if cli.no_images {
            self.images.enabled = false;
        }
        if let Some(mode) = cli.mermaid {
            self.mermaid.mode = mode;
        }
        if cli.watch {
            self.watch = true;
        }
        if cli.no_watch {
            self.watch = false;
        }
        self.no_color = cli.no_color || env::var_os("NO_COLOR").is_some();
        self
    }

    /// Whether OSC 66 heading scaling should be emitted.
    #[must_use]
    pub fn text_sizing_enabled(&self) -> bool {
        if let Ok(value) = env::var("MDR_TEXT_SIZING") {
            match value.trim().to_ascii_lowercase().as_str() {
                "1" | "on" | "true" | "yes" => return true,
                "0" | "off" | "false" | "no" => return false,
                _ => {}
            }
        }

        match self.render.text_sizing {
            TextSizingMode::On => true,
            TextSizingMode::Off => false,
            TextSizingMode::Auto => {
                // tmux may pass OSC 66 through, but sizing and reflow are too
                // unreliable there for automatic use.
                if env::var_os("TMUX").is_some() {
                    return false;
                }
                let term = env::var("TERM").unwrap_or_default();
                let program = env::var("TERM_PROGRAM").unwrap_or_default();
                auto_text_sizing(&term, &program)
            }
        }
    }
}

/// Automatic OSC 66 policy.
///
/// Ghostty parses OSC 66 but does not render it yet, which can make headings
/// disappear. Keep automatic sizing to Kitty; users can force it with
/// `--text-sizing on`.
fn auto_text_sizing(term: &str, program: &str) -> bool {
    let term = term.to_ascii_lowercase();
    let program = program.to_ascii_lowercase();
    if program == "ghostty" {
        return false;
    }
    term.contains("kitty") || program == "kitty"
}

fn default_path() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(dir).join("mdr").join("config.toml"));
    }
    env::var_os("HOME").map(|home| {
        PathBuf::from(home)
            .join(".config")
            .join("mdr")
            .join("config.toml")
    })
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{Config, FileConfig, auto_text_sizing};
    use crate::{cli::Cli, options::ThemeChoice};

    #[test]
    fn auto_text_sizing_is_kitty_only() {
        assert!(auto_text_sizing("xterm-kitty", ""));
        assert!(auto_text_sizing("xterm-256color", "kitty"));
        assert!(!auto_text_sizing("xterm-ghostty", "ghostty"));
        assert!(!auto_text_sizing("xterm-kitty", "ghostty"));
        assert!(!auto_text_sizing("xterm-256color", ""));
    }

    #[test]
    fn defaults_are_book_like_and_watchful() {
        let config = Config::default();
        assert_eq!(config.render.width, 100);
        assert_eq!(config.render.theme, ThemeChoice::Auto);
        assert!(config.images.enabled);
        assert!(config.images.remote);
        assert!(config.watch);
    }

    #[test]
    fn parses_file_config() {
        let file: FileConfig = toml::from_str(
            r#"
            watch = false

            [render]
            width = 80
            theme = "light"

            [images]
            remote = false
            allow_http = true

            [mermaid]
            mode = "off"
            "#,
        )
        .unwrap_or_else(|error| panic!("config should parse: {error}"));

        assert_eq!(file.render.width, 80);
        assert_eq!(file.render.theme, ThemeChoice::Light);
        assert!(!file.images.remote);
        assert!(file.images.allow_http);
        assert!(!file.watch);
    }

    #[test]
    fn cli_overrides_file_config() {
        let cli = Cli::parse_from([
            "mdr",
            "--width",
            "72",
            "--offline",
            "--no-images",
            "--no-watch",
            "--no-color",
            "--theme",
            "dark",
        ]);
        let config = Config::default().with_cli(&cli);

        assert_eq!(config.render.width, 72);
        assert_eq!(config.render.theme, ThemeChoice::Dark);
        assert!(!config.images.remote);
        assert!(!config.images.enabled);
        assert!(!config.watch);
        assert!(config.no_color);
    }

    #[test]
    fn width_is_clamped() {
        let cli = Cli::parse_from(["mdr", "--width", "5"]);
        let config = Config::default().with_cli(&cli);
        assert_eq!(config.render.width, 20);
    }
}
