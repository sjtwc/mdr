use std::{
    collections::{BTreeSet, HashMap},
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use image::{ImageFormat, ImageReader};
use sha2::{Digest, Sha256};

use super::{ImageAsset, ImageMap, MAX_PIXELS, encode_png};
use crate::{doc::Document, options::MermaidMode};

/// Rendering state for one Mermaid source block.
#[derive(Debug, Clone)]
pub enum MermaidState {
    Pending,
    Ready,
    Failed(String),
}

pub type MermaidMap = HashMap<String, MermaidState>;

/// Resolved Mermaid rendering settings.
#[derive(Debug, Clone)]
pub struct MermaidOptions {
    pub command: Option<String>,
    pub cache_dir: Option<PathBuf>,
    pub cache_max_bytes: u64,
    pub timeout: Duration,
    pub dark: bool,
    pub max_pixels: u64,
}

impl Default for MermaidOptions {
    fn default() -> Self {
        Self {
            command: None,
            cache_dir: None,
            cache_max_bytes: 0,
            timeout: Duration::from_secs(20),
            dark: true,
            max_pixels: 64 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone)]
struct MermaidRequest {
    key: String,
    id: u32,
    source: String,
}

#[derive(Debug)]
pub struct MermaidResult {
    pub key: String,
    pub result: Result<ImageAsset, String>,
}

#[derive(Debug, Default)]
pub struct PreparedMermaid {
    pub states: MermaidMap,
    pub images: ImageMap,
    pub pending: usize,
    pub receiver: Option<Receiver<MermaidResult>>,
    pub next_id: u32,
}

/// Resolve the renderer command.
///
/// `Auto` uses `mmdc` only if it is already installed. `On` additionally allows
/// `npx @mermaid-js/mermaid-cli`. An explicit command or `MDR_MERMAID_CMD`
/// overrides detection.
#[must_use]
pub fn resolve_command(
    mode: MermaidMode,
    configured: &str,
    env_override: Option<&str>,
) -> Option<String> {
    if mode == MermaidMode::Off {
        return None;
    }
    if let Some(command) = env_override.filter(|command| !command.trim().is_empty()) {
        return Some(command.trim().to_string());
    }
    if !configured.trim().is_empty() {
        return Some(configured.trim().to_string());
    }
    if mmdc_available() {
        return Some("mmdc".to_string());
    }
    if mode == MermaidMode::On {
        Some("npx -y @mermaid-js/mermaid-cli".to_string())
    } else {
        None
    }
}

/// Stable cache and layout key for a Mermaid source block.
#[must_use]
pub fn key(source: &str, dark: bool) -> String {
    let digest = Sha256::digest(source.as_bytes());
    let theme = if dark { "dark" } else { "light" };
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    format!("mermaid:{theme}:{hex}")
}

/// Prepare Mermaid blocks: cache hits become images immediately, misses are
/// scheduled for background rendering.
#[must_use]
pub fn prepare(document: &Document, options: &MermaidOptions, next_id: u32) -> PreparedMermaid {
    if options.command.is_none() {
        return PreparedMermaid {
            next_id,
            ..PreparedMermaid::default()
        };
    }

    let mut sources = BTreeSet::new();
    collect_sources(&document.blocks, &mut sources);

    let mut prepared = PreparedMermaid {
        next_id,
        ..PreparedMermaid::default()
    };
    let mut requests = Vec::new();

    for source in sources {
        let mermaid_key = key(&source, options.dark);
        let id = prepared.next_id;
        prepared.next_id = prepared.next_id.saturating_add(1);

        if let Some(asset) = load_cached(id, &mermaid_key, options) {
            prepared
                .states
                .insert(mermaid_key.clone(), MermaidState::Ready);
            prepared
                .images
                .insert(mermaid_key, std::sync::Arc::new(asset));
        } else {
            prepared
                .states
                .insert(mermaid_key.clone(), MermaidState::Pending);
            prepared.pending = prepared.pending.saturating_add(1);
            requests.push(MermaidRequest {
                key: mermaid_key,
                id,
                source,
            });
        }
    }

    if !requests.is_empty() {
        prepared.receiver = Some(start(requests, options.clone()));
    }
    prepared
}

fn collect_sources(blocks: &[crate::doc::Block], out: &mut BTreeSet<String>) {
    for block in blocks {
        match block {
            crate::doc::Block::Mermaid { code } => {
                out.insert(code.clone());
            }
            crate::doc::Block::Quote { blocks } | crate::doc::Block::Callout { blocks, .. } => {
                collect_sources(blocks, out);
            }
            crate::doc::Block::FootnoteDefinition { blocks, .. } => collect_sources(blocks, out),
            crate::doc::Block::List { items, .. } => {
                for item in items {
                    collect_sources(&item.blocks, out);
                }
            }
            _ => {}
        }
    }
}

fn start(requests: Vec<MermaidRequest>, options: MermaidOptions) -> Receiver<MermaidResult> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || worker(requests, sender, options));
    receiver
}

fn worker(requests: Vec<MermaidRequest>, sender: Sender<MermaidResult>, options: MermaidOptions) {
    for request in requests {
        let result = render(&request, &options);
        let output = MermaidResult {
            key: request.key,
            result,
        };
        if sender.send(output).is_err() {
            break;
        }
    }
}

fn render(request: &MermaidRequest, options: &MermaidOptions) -> Result<ImageAsset, String> {
    if let Some(asset) = load_cached(request.id, &request.key, options) {
        return Ok(asset);
    }

    let command = options
        .command
        .as_deref()
        .ok_or_else(|| "no Mermaid renderer configured".to_string())?;
    let mut parts = command.split_whitespace();
    let program = parts
        .next()
        .ok_or_else(|| "empty Mermaid renderer command".to_string())?;

    let suffix = request
        .key
        .rsplit(':')
        .next()
        .unwrap_or("diagram")
        .to_string();
    let temporary_dir = std::env::temp_dir();
    let input = temporary_dir.join(format!("mdr-mermaid-{}-{suffix}.mmd", std::process::id()));
    let output = temporary_dir.join(format!("mdr-mermaid-{}-{suffix}.png", std::process::id()));
    if fs::write(&input, request.source.as_bytes()).is_err() {
        return Err("failed to write Mermaid input".to_string());
    }
    let _ = fs::remove_file(&output);

    let mut command = Command::new(program);
    command.args(parts);
    command.args([
        "-i",
        input.to_string_lossy().as_ref(),
        "-o",
        output.to_string_lossy().as_ref(),
        "-b",
        "transparent",
        "-t",
        if options.dark { "dark" } else { "neutral" },
        "--size",
        "1600",
    ]);
    command.stdout(Stdio::null()).stderr(Stdio::null());

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let _ = fs::remove_file(&input);
            return Err(format!("failed to start Mermaid renderer: {error}"));
        }
    };

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= options.timeout => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(&input);
                let _ = fs::remove_file(&output);
                return Err("Mermaid rendering timed out".to_string());
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(error) => {
                let _ = fs::remove_file(&input);
                return Err(format!("failed to wait for Mermaid renderer: {error}"));
            }
        }
    };
    let _ = fs::remove_file(&input);

    if !status.success() {
        let _ = fs::remove_file(&output);
        return Err(format!("Mermaid renderer exited with {status}"));
    }
    let png = fs::read(&output)
        .map_err(|error| format!("failed to read rendered Mermaid PNG: {error}"))?;
    let _ = fs::remove_file(&output);

    let asset = asset_from_png(request.id, &request.key, png, options.max_pixels)
        .map_err(|error| format!("failed to decode rendered Mermaid PNG: {error:#}"))?;

    if let Some(dir) = &options.cache_dir {
        write_cache(dir, &request.key, &asset.png, options.cache_max_bytes);
    }
    Ok(asset)
}

fn asset_from_png(id: u32, source: &str, png: Vec<u8>, max_pixels: u64) -> Result<ImageAsset> {
    let reader = ImageReader::new(Cursor::new(png.as_slice()))
        .with_guessed_format()
        .context("invalid PNG")?;
    let Some(format) = reader.format() else {
        bail!("unknown image format");
    };
    if format != ImageFormat::Png {
        bail!("Mermaid renderer did not produce a PNG");
    }
    let (width, height) = reader
        .into_dimensions()
        .context("failed to read rendered dimensions")?;
    if width == 0 || height == 0 {
        bail!("empty rendered diagram");
    }
    if u64::from(width).saturating_mul(u64::from(height)) > max_pixels {
        bail!("rendered diagram exceeds the pixel limit");
    }

    let mut image = image::load_from_memory_with_format(&png, ImageFormat::Png)
        .context("failed to decode rendered diagram")?;
    let (pixel_width, pixel_height) = (image.width(), image.height());
    if image.width() > MAX_PIXELS || image.height() > MAX_PIXELS {
        image = image.thumbnail(MAX_PIXELS, MAX_PIXELS);
        let png = encode_png(&image)?;
        return Ok(ImageAsset {
            id,
            source: source.to_string(),
            pixel_width: image.width(),
            pixel_height: image.height(),
            png,
            caption: "mermaid diagram".to_string(),
        });
    }

    Ok(ImageAsset {
        id,
        source: source.to_string(),
        pixel_width,
        pixel_height,
        png,
        caption: "mermaid diagram".to_string(),
    })
}

fn load_cached(id: u32, key: &str, options: &MermaidOptions) -> Option<ImageAsset> {
    let dir = options.cache_dir.as_ref()?;
    let path = cache_path(dir, key);
    let png = fs::read(&path).ok()?;
    match asset_from_png(id, key, png, options.max_pixels) {
        Ok(asset) => Some(asset),
        Err(_) => {
            let _ = fs::remove_file(path);
            None
        }
    }
}

fn cache_path(dir: &Path, key: &str) -> PathBuf {
    let name = key.rsplit(':').next().unwrap_or(key);
    dir.join("mermaid").join(format!("{name}.png"))
}

fn write_cache(dir: &Path, key: &str, png: &[u8], max_bytes: u64) {
    if max_bytes == 0 {
        return;
    }
    let path = cache_path(dir, key);
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    if fs::write(&temporary, png).is_err() {
        let _ = fs::remove_file(&temporary);
        return;
    }
    if fs::rename(&temporary, &path).is_err() {
        let _ = fs::remove_file(&temporary);
        return;
    }
    prune_cache(parent, max_bytes);
}

fn prune_cache(dir: &Path, max_bytes: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files = Vec::new();
    let mut total = 0_u64;
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        total = total.saturating_add(metadata.len());
        files.push((metadata.modified().ok(), metadata.len(), entry.path()));
    }
    if total <= max_bytes {
        return;
    }
    files.sort_by_key(|(modified, _, _)| *modified);
    for (_, length, path) in files {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(length);
        }
    }
}

fn mmdc_available() -> bool {
    Command::new("mmdc")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::{key, resolve_command};
    use crate::options::MermaidMode;

    #[test]
    fn keys_are_stable_and_theme_specific() {
        let dark = key("graph TD; A-->B;", true);
        let light = key("graph TD; A-->B;", false);
        assert_eq!(dark, key("graph TD; A-->B;", true));
        assert_ne!(dark, light);
        assert!(dark.starts_with("mermaid:dark:"));
    }

    #[test]
    fn explicit_commands_override_detection() {
        assert_eq!(
            resolve_command(MermaidMode::Auto, "fake-mmdc", None),
            Some("fake-mmdc".to_string())
        );
        assert_eq!(resolve_command(MermaidMode::Off, "fake-mmdc", None), None);
        assert_eq!(
            resolve_command(MermaidMode::Auto, "", Some("env-mmdc")),
            Some("env-mmdc".to_string())
        );
    }
}
