use std::{
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{
    cli::{Cli, ConfigCommand},
    options::{MermaidMode, SidebarMode, TextSizingMode, ThemeChoice},
    watch,
};

const DEFAULT_WIDTH: u16 = 100;
const MIN_WIDTH: u16 = 20;
const MAX_WIDTH: u16 = 240;

const DEFAULT_SIDEBAR_WIDTH: u16 = 28;
const MIN_SIDEBAR_WIDTH: u16 = 16;
const MAX_SIDEBAR_WIDTH: u16 = 48;
const MIN_SIDEBAR_COLUMNS: u16 = 60;
const MAX_SIDEBAR_COLUMNS: u16 = 240;

const MIN_WATCH_MS: u64 = 50;
const MAX_WATCH_MS: u64 = 5_000;

const DEFAULT_IMAGES_TIMEOUT: u64 = 10;
const MIN_IMAGES_TIMEOUT: u64 = 1;
const MAX_IMAGES_TIMEOUT: u64 = 300;
const MAX_IMAGES_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_IMAGES_PIXELS: u64 = 1_000_000_000;
const MAX_CACHE_MB: u64 = 4_096;
const MAX_IMAGE_HEIGHT: u16 = 200;

const DEFAULT_CONFIG_TEMPLATE: &str = r#"# mdr configuration
#
# Precedence: defaults < this file < project .mdr.toml < environment < CLI.

# Legacy file-watch toggle. [reader].watch overrides it when present.
watch = true

# Empty means $XDG_CACHE_HOME/mdr or ~/.cache/mdr.
cache_dir = ""

[render]
# 20..=240
width = 100
# auto | light | dark
theme = "auto"
# auto | on | off
text_sizing = "auto"

[ui]
# auto | on | off
sidebar = "auto"
# 16..=48
sidebar_width = 28
# 60..=240
sidebar_min_columns = 100

[reader]
watch = true
# 50..=5000
watch_debounce_ms = 250
watch_poll_ms = 400

[images]
enabled = true
remote = true
allow_http = false
# 1..=300
timeout_seconds = 10
max_bytes = 10485760
max_pixels = 67108864
# 0..=4096
cache_mb = 256
# 1..=200
max_image_height = 30

[mermaid]
# auto | on | off
mode = "auto"
cmd = ""
"#;

/// Effective runtime configuration.
#[derive(Debug, Clone, Default)]
pub struct Config {
    pub render: RenderConfig,
    pub ui: UiConfig,
    pub reader: ReaderConfig,
    pub images: ImagesConfig,
    pub mermaid: MermaidConfig,
    pub cache_dir: Option<PathBuf>,
    pub no_color: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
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

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct UiConfig {
    pub sidebar: SidebarMode,
    pub sidebar_width: u16,
    pub sidebar_min_columns: u16,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            sidebar: SidebarMode::Auto,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            sidebar_min_columns: 100,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct ReaderConfig {
    pub watch: bool,
    pub watch_debounce_ms: u64,
    pub watch_poll_ms: u64,
}

impl Default for ReaderConfig {
    fn default() -> Self {
        Self {
            watch: true,
            watch_debounce_ms: u64::try_from(watch::DEBOUNCE.as_millis()).unwrap_or(250),
            watch_poll_ms: u64::try_from(watch::POLL_INTERVAL.as_millis()).unwrap_or(400),
        }
    }
}

impl ReaderConfig {
    #[must_use]
    pub fn watch_debounce(&self) -> Duration {
        Duration::from_millis(self.watch_debounce_ms)
    }

    #[must_use]
    pub fn watch_poll(&self) -> Duration {
        Duration::from_millis(self.watch_poll_ms)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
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
            timeout_seconds: DEFAULT_IMAGES_TIMEOUT,
            max_bytes: 10 * 1024 * 1024,
            max_pixels: 64 * 1024 * 1024,
            cache_mb: 256,
            max_image_height: 30,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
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

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct FileConfig {
    render: RenderConfig,
    ui: UiConfig,
    reader: ReaderFileConfig,
    images: ImagesConfig,
    mermaid: MermaidConfig,
    cache_dir: Option<String>,
    watch: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct ReaderFileConfig {
    watch: Option<bool>,
    watch_debounce_ms: u64,
    watch_poll_ms: u64,
}

impl Default for ReaderFileConfig {
    fn default() -> Self {
        let reader = ReaderConfig::default();
        Self {
            watch: None,
            watch_debounce_ms: reader.watch_debounce_ms,
            watch_poll_ms: reader.watch_poll_ms,
        }
    }
}

impl Config {
    /// Load configuration from an explicit path, `MDR_CONFIG`, or the XDG default,
    /// then layer a project `.mdr.toml` discovered from the document.
    ///
    /// A missing file is not an error: built-in defaults are used.
    pub fn load(
        explicit: Option<&Path>,
        document: Option<&Path>,
        no_project: bool,
    ) -> Result<Self> {
        let user_path = user_config_path(explicit);
        let user = read_toml_value(user_path.as_deref())?;

        let mut load_warnings = Vec::new();
        let project = if no_project {
            None
        } else {
            match project_config_path(document) {
                Some(path) => match read_toml_value(Some(&path)) {
                    Ok(value) => value,
                    Err(error) => {
                        load_warnings.push(format!("{error:#}; ignoring project config"));
                        None
                    }
                },
                None => None,
            }
        };

        let mut config = Self::from_value(merge_values(user.unwrap_or_else(empty_table), project))?;
        config.warnings.splice(0..0, load_warnings);

        if let Some(dir) = env::var_os("MDR_CACHE_DIR") {
            config.cache_dir = expand_dir(&dir.to_string_lossy());
        }
        Ok(config)
    }

    fn from_value(value: toml::Value) -> Result<Self> {
        let file: FileConfig = value
            .clone()
            .try_into()
            .context("failed to parse configuration")?;
        let mut warnings = Vec::new();
        warn_unknown_keys(&value, &mut warnings);

        Ok(Self {
            render: file.render,
            ui: file.ui,
            reader: ReaderConfig {
                watch: file.reader.watch.or(file.watch).unwrap_or(true),
                watch_debounce_ms: file.reader.watch_debounce_ms,
                watch_poll_ms: file.reader.watch_poll_ms,
            },
            images: file.images,
            mermaid: file.mermaid,
            cache_dir: file.cache_dir.and_then(|dir| expand_dir(&dir)),
            no_color: false,
            warnings,
        })
    }

    /// Apply environment and command-line overrides on top of file/default
    /// configuration.
    #[must_use]
    pub fn with_cli(mut self, cli: &Cli) -> Self {
        if let Some(mode) = text_sizing_from_env() {
            self.render.text_sizing = mode;
        }
        if let Some(width) = cli.width {
            self.render.width = width;
        }
        if let Some(theme) = cli.theme {
            self.render.theme = theme;
        }
        if let Some(text_sizing) = cli.text_sizing {
            self.render.text_sizing = text_sizing;
        }
        if let Some(sidebar) = cli.sidebar {
            self.ui.sidebar = sidebar;
        }
        if let Some(width) = cli.sidebar_width {
            self.ui.sidebar_width = width;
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
            self.reader.watch = true;
        }
        if cli.no_watch {
            self.reader.watch = false;
        }
        self.no_color = cli.no_color || env::var_os("NO_COLOR").is_some();
        self.normalize();
        self
    }

    fn normalize(&mut self) {
        clamp_u16(
            &mut self.render.width,
            MIN_WIDTH,
            MAX_WIDTH,
            "render.width",
            &mut self.warnings,
        );
        clamp_u16(
            &mut self.ui.sidebar_width,
            MIN_SIDEBAR_WIDTH,
            MAX_SIDEBAR_WIDTH,
            "ui.sidebar_width",
            &mut self.warnings,
        );
        clamp_u16(
            &mut self.ui.sidebar_min_columns,
            MIN_SIDEBAR_COLUMNS,
            MAX_SIDEBAR_COLUMNS,
            "ui.sidebar_min_columns",
            &mut self.warnings,
        );
        clamp_u64(
            &mut self.reader.watch_debounce_ms,
            MIN_WATCH_MS,
            MAX_WATCH_MS,
            "reader.watch_debounce_ms",
            &mut self.warnings,
        );
        clamp_u64(
            &mut self.reader.watch_poll_ms,
            MIN_WATCH_MS,
            MAX_WATCH_MS,
            "reader.watch_poll_ms",
            &mut self.warnings,
        );
        clamp_u64(
            &mut self.images.timeout_seconds,
            MIN_IMAGES_TIMEOUT,
            MAX_IMAGES_TIMEOUT,
            "images.timeout_seconds",
            &mut self.warnings,
        );
        clamp_u64(
            &mut self.images.max_bytes,
            1,
            MAX_IMAGES_BYTES,
            "images.max_bytes",
            &mut self.warnings,
        );
        clamp_u64(
            &mut self.images.max_pixels,
            1,
            MAX_IMAGES_PIXELS,
            "images.max_pixels",
            &mut self.warnings,
        );
        clamp_u64(
            &mut self.images.cache_mb,
            0,
            MAX_CACHE_MB,
            "images.cache_mb",
            &mut self.warnings,
        );
        clamp_u16(
            &mut self.images.max_image_height,
            1,
            MAX_IMAGE_HEIGHT,
            "images.max_image_height",
            &mut self.warnings,
        );
    }

    /// Whether OSC 66 heading scaling should be emitted.
    #[must_use]
    pub fn text_sizing_enabled(&self) -> bool {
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

    /// Serialize the effective configuration for `mdr config show`.
    pub fn to_toml(&self) -> Result<String> {
        #[derive(Serialize)]
        struct Snapshot<'a> {
            cache_dir: String,
            render: &'a RenderConfig,
            ui: &'a UiConfig,
            reader: &'a ReaderConfig,
            images: &'a ImagesConfig,
            mermaid: &'a MermaidConfig,
        }

        let snapshot = Snapshot {
            cache_dir: self
                .cache_dir
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            render: &self.render,
            ui: &self.ui,
            reader: &self.reader,
            images: &self.images,
            mermaid: &self.mermaid,
        };
        toml::to_string_pretty(&snapshot).context("failed to serialize configuration")
    }
}

/// Handle `mdr config ...` without reading a document.
pub fn run_command(command: &ConfigCommand, cli: &Cli) -> Result<()> {
    match command {
        ConfigCommand::Path => {
            let path = user_config_path(cli.config.as_deref())
                .context("could not determine a config path")?;
            println!("{}", path.display());
        }
        ConfigCommand::Show { file } => {
            let config = Config::load(
                cli.config.as_deref(),
                file.as_deref(),
                cli.no_project_config,
            )?
            .with_cli(cli);
            print!("{}", config.to_toml()?);
        }
        ConfigCommand::Validate { file } => {
            let config = Config::load(
                cli.config.as_deref(),
                file.as_deref(),
                cli.no_project_config,
            )?
            .with_cli(cli);
            for warning in &config.warnings {
                eprintln!("mdr: config: {warning}");
            }
            println!("config ok");
        }
        ConfigCommand::Init { force } => {
            let path = user_config_path(cli.config.as_deref())
                .context("could not determine a config path")?;
            if path.exists() && !force {
                bail!(
                    "config already exists at {} (use --force to overwrite)",
                    path.display()
                );
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create {}", parent.display()))?;
            }
            fs::write(&path, DEFAULT_CONFIG_TEMPLATE)
                .with_context(|| format!("failed to write {}", path.display()))?;
            println!("wrote {}", path.display());
        }
    }
    Ok(())
}

/// The user config path selected by `--config`, `MDR_CONFIG`, or XDG.
#[must_use]
pub fn user_config_path(explicit: Option<&Path>) -> Option<PathBuf> {
    explicit
        .map(Path::to_path_buf)
        .or_else(|| env::var_os("MDR_CONFIG").map(PathBuf::from))
        .or_else(default_path)
}

fn read_toml_value(path: Option<&Path>) -> Result<Option<toml::Value>> {
    let Some(path) = path else {
        return Ok(None);
    };
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(path)
        .with_context(|| format!("failed to read config {}", path.display()))?;
    if text.trim().is_empty() {
        return Ok(Some(empty_table()));
    }
    let value = toml::from_str(&text)
        .with_context(|| format!("failed to parse config {}", path.display()))?;
    Ok(Some(value))
}

fn empty_table() -> toml::Value {
    toml::Value::Table(toml::Table::new())
}

fn merge_values(mut base: toml::Value, overlay: Option<toml::Value>) -> toml::Value {
    if let Some(overlay) = overlay {
        merge_into(&mut base, overlay);
    }
    base
}

fn merge_into(base: &mut toml::Value, overlay: toml::Value) {
    match (base, overlay) {
        (toml::Value::Table(base_table), toml::Value::Table(overlay_table)) => {
            for (key, value) in overlay_table {
                match base_table.get_mut(&key) {
                    Some(base_value) => merge_into(base_value, value),
                    None => {
                        base_table.insert(key, value);
                    }
                }
            }
        }
        (base, overlay) => *base = overlay,
    }
}

fn project_config_path(document: Option<&Path>) -> Option<PathBuf> {
    let document = document?;
    let parent = document.parent().unwrap_or_else(|| Path::new("."));
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };

    let mut current = Some(parent.to_path_buf());
    while let Some(dir) = current {
        let candidate = dir.join(".mdr.toml");
        if candidate.is_file() {
            return Some(candidate);
        }
        current = dir.parent().map(Path::to_path_buf);
    }
    None
}

fn warn_unknown_keys(value: &toml::Value, warnings: &mut Vec<String>) {
    let Some(table) = value.as_table() else {
        return;
    };

    for key in table.keys() {
        if !matches!(
            key.as_str(),
            "watch" | "cache_dir" | "render" | "ui" | "reader" | "images" | "mermaid"
        ) {
            warnings.push(format!("unknown config key `{key}`"));
        }
    }

    for (name, allowed) in [
        ("render", &["width", "theme", "text_sizing"][..]),
        (
            "ui",
            &["sidebar", "sidebar_width", "sidebar_min_columns"][..],
        ),
        (
            "reader",
            &["watch", "watch_debounce_ms", "watch_poll_ms"][..],
        ),
        (
            "images",
            &[
                "enabled",
                "remote",
                "allow_http",
                "timeout_seconds",
                "max_bytes",
                "max_pixels",
                "cache_mb",
                "max_image_height",
            ][..],
        ),
        ("mermaid", &["mode", "cmd"][..]),
    ] {
        let Some(section) = table.get(name).and_then(toml::Value::as_table) else {
            continue;
        };
        for key in section.keys() {
            if !allowed.contains(&key.as_str()) {
                warnings.push(format!("unknown config key `{name}.{key}`"));
            }
        }
    }
}

fn expand_dir(value: &str) -> Option<PathBuf> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Some(rest) = value.strip_prefix("~/") {
        return env::var_os("HOME").map(|home| PathBuf::from(home).join(rest));
    }
    Some(PathBuf::from(value))
}

fn text_sizing_from_env() -> Option<TextSizingMode> {
    let value = env::var("MDR_TEXT_SIZING").ok()?;
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(TextSizingMode::On),
        "0" | "off" | "false" | "no" => Some(TextSizingMode::Off),
        _ => None,
    }
}

fn clamp_u16(value: &mut u16, min: u16, max: u16, name: &str, warnings: &mut Vec<String>) {
    if *value < min {
        warnings.push(format!("{name} {value} is below {min}; using {min}"));
        *value = min;
    } else if *value > max {
        warnings.push(format!("{name} {value} is above {max}; using {max}"));
        *value = max;
    }
}

fn clamp_u64(value: &mut u64, min: u64, max: u64, name: &str, warnings: &mut Vec<String>) {
    if *value < min {
        warnings.push(format!("{name} {value} is below {min}; using {min}"));
        *value = min;
    } else if *value > max {
        warnings.push(format!("{name} {value} is above {max}; using {max}"));
        *value = max;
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

    use super::{Config, FileConfig, auto_text_sizing, merge_values, project_config_path};
    use crate::{
        cli::Cli,
        options::{SidebarMode, ThemeChoice},
    };
    use tempfile::tempdir;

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
        assert_eq!(config.ui.sidebar, SidebarMode::Auto);
        assert_eq!(config.ui.sidebar_width, 28);
        assert!(config.images.enabled);
        assert!(config.images.remote);
        assert!(config.reader.watch);
        assert!(config.cache_dir.is_none());
    }

    #[test]
    fn parses_file_config() {
        let file: FileConfig = toml::from_str(
            r#"
            watch = false
            cache_dir = "/tmp/mdr-cache"

            [render]
            width = 80
            theme = "light"

            [ui]
            sidebar = "off"
            sidebar_width = 24

            [reader]
            watch_debounce_ms = 100
            watch_poll_ms = 200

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
        assert_eq!(file.ui.sidebar, SidebarMode::Off);
        assert_eq!(file.ui.sidebar_width, 24);
        assert_eq!(file.reader.watch_debounce_ms, 100);
        assert_eq!(file.reader.watch_poll_ms, 200);
        assert!(!file.images.remote);
        assert!(file.images.allow_http);
        assert_eq!(file.watch, Some(false));
    }

    #[test]
    fn legacy_watch_and_reader_watch_layer() {
        let value: toml::Value = toml::from_str("watch = false").expect("legacy watch");
        let config = Config::from_value(value).expect("config");
        assert!(!config.reader.watch);

        let value: toml::Value =
            toml::from_str("watch = false\n[reader]\nwatch = true").expect("reader watch");
        let config = Config::from_value(value).expect("config");
        assert!(config.reader.watch);
    }

    #[test]
    fn project_config_overrides_user_config() {
        let user: toml::Value =
            toml::from_str("[render]\nwidth = 80\ntheme = \"light\"").expect("user");
        let project: toml::Value =
            toml::from_str("[render]\nwidth = 60\n[ui]\nsidebar = \"off\"").expect("project");
        let config = Config::from_value(merge_values(user, Some(project))).expect("config");

        assert_eq!(config.render.width, 60);
        assert_eq!(config.render.theme, ThemeChoice::Light);
        assert_eq!(config.ui.sidebar, SidebarMode::Off);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let value: toml::Value = toml::from_str(
            "[render]\nwidth = 5\n[ui]\nsidebar_width = 99\n[images]\nmax_image_height = 0",
        )
        .expect("config");
        let config = Config::from_value(value)
            .expect("config")
            .with_cli(&Cli::parse_from(["mdr"]));

        assert_eq!(config.render.width, 20);
        assert_eq!(config.ui.sidebar_width, 48);
        assert_eq!(config.images.max_image_height, 1);
        assert!(!config.warnings.is_empty());
    }

    #[test]
    fn unknown_keys_are_reported() {
        let value: toml::Value =
            toml::from_str("[render]\nwidht = 80\n[ui]\nsidebar = \"auto\"").expect("config");
        let config = Config::from_value(value).expect("config");
        assert!(
            config
                .warnings
                .iter()
                .any(|warning| warning.contains("render.widht"))
        );
    }

    #[test]
    fn project_config_is_discovered_upward() {
        let dir = tempdir().expect("temp dir");
        let nested = dir.path().join("a").join("b");
        std::fs::create_dir_all(&nested).expect("create dirs");
        let config_path = dir.path().join(".mdr.toml");
        std::fs::write(&config_path, "[render]\nwidth = 70\n").expect("write config");

        let document = nested.join("doc.md");
        std::fs::write(&document, "# Doc\n").expect("write document");
        assert_eq!(project_config_path(Some(&document)), Some(config_path));
    }

    #[test]
    fn invalid_project_config_warns_and_is_ignored() {
        let dir = tempdir().expect("temp dir");
        let document = dir.path().join("doc.md");
        std::fs::write(&document, "# Doc\n").expect("write document");
        std::fs::write(dir.path().join(".mdr.toml"), "not = [valid").expect("write config");
        let missing_user = dir.path().join("missing-user.toml");

        let config =
            Config::load(Some(&missing_user), Some(&document), false).expect("config should load");
        assert!(
            config
                .warnings
                .iter()
                .any(|warning| warning.contains("ignoring project config"))
        );
    }

    #[test]
    fn cli_overrides_file_config() {
        let cli = Cli::parse_from([
            "mdr",
            "--width",
            "72",
            "--sidebar",
            "off",
            "--sidebar-width",
            "22",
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
        assert_eq!(config.ui.sidebar, SidebarMode::Off);
        assert_eq!(config.ui.sidebar_width, 22);
        assert!(!config.images.remote);
        assert!(!config.images.enabled);
        assert!(!config.reader.watch);
        assert!(config.no_color);
    }

    #[test]
    fn width_is_clamped() {
        let cli = Cli::parse_from(["mdr", "--width", "5"]);
        let config = Config::default().with_cli(&cli);
        assert_eq!(config.render.width, 20);
    }

    #[test]
    fn serializes_effective_config() {
        let config = Config::default().with_cli(&Cli::parse_from(["mdr"]));
        let toml = config.to_toml().expect("serialize");
        assert!(toml.contains("[ui]"));
        assert!(toml.contains("sidebar = \"auto\""));
        assert!(toml.contains("[reader]"));
        assert!(toml.contains("watch_debounce_ms"));
    }
}
