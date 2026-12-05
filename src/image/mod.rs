//! Image resolution, decode, prescale, cache, and remote fetch.

pub mod mermaid;
mod remote;
mod svg;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    env, fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{Arc, mpsc::Receiver},
};

use anyhow::{Context, Result, bail};
use image::{DynamicImage, ImageFormat, ImageReader};

use crate::doc::{Block, Document, ListItem};

pub use mermaid::{MermaidMap, MermaidOptions, MermaidResult, MermaidState};
pub use remote::{RemoteConfig, RemoteRequest, RemoteResult, fetch_remote, start_remote};

/// Fallback cell size when the terminal does not report pixel metrics.
pub const CELL_WIDTH: u32 = 8;
pub const CELL_HEIGHT: u32 = 17;
/// Cap the decoded pixels we keep in memory before transmitting.
pub const MAX_PIXELS: u32 = 2048;

/// A decoded image ready for Kitty transmission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageAsset {
    pub id: u32,
    pub source: String,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub png: Vec<u8>,
    pub caption: String,
}

/// Images keyed by the Markdown source string.
pub type ImageMap = HashMap<String, Arc<ImageAsset>>;

/// Result of resolving images before the reader starts.
#[derive(Debug, Default)]
pub struct PreparedImages {
    pub images: ImageMap,
    pub pending: HashSet<String>,
    pub receiver: Option<Receiver<RemoteResult>>,
    pub mermaid: MermaidMap,
    pub mermaid_receiver: Option<Receiver<MermaidResult>>,
}

/// Load local images and schedule remote images for background fetching.
#[must_use]
pub fn prepare(
    document: &Document,
    base_dir: Option<&Path>,
    enabled: bool,
    remote: &RemoteConfig,
    mermaid: &MermaidOptions,
) -> PreparedImages {
    if !enabled {
        return PreparedImages::default();
    }

    let mut sources = BTreeSet::new();
    collect_sources(&document.blocks, &mut sources);

    let mut images = ImageMap::new();
    let mut pending = HashSet::new();
    let mut requests = Vec::new();
    let mut next_id = 1_u32;

    for source in sources {
        if is_remote(&source) {
            let caption = caption_for(&source);
            if let Some(asset) = remote::load_cached(next_id, &source, &caption, remote) {
                images.insert(source, Arc::new(asset));
                next_id += 1;
                continue;
            }
            if remote.enabled {
                pending.insert(source.clone());
                requests.push(RemoteRequest {
                    id: next_id,
                    source,
                    caption,
                });
                next_id += 1;
            }
            continue;
        }

        let path = resolve_path(&source, base_dir);
        let caption = caption_for(&source);
        if let Ok(asset) = load_local(
            next_id,
            &path,
            &caption,
            remote.max_bytes,
            remote.max_pixels,
        ) {
            images.insert(source, Arc::new(asset));
            next_id += 1;
        }
    }

    let receiver = if requests.is_empty() {
        None
    } else {
        Some(start_remote(requests, remote.clone()))
    };

    let prepared_mermaid = if enabled {
        mermaid::prepare(document, mermaid, next_id)
    } else {
        mermaid::PreparedMermaid {
            next_id,
            ..mermaid::PreparedMermaid::default()
        }
    };
    images.extend(prepared_mermaid.images);

    PreparedImages {
        images,
        pending,
        receiver,
        mermaid: prepared_mermaid.states,
        mermaid_receiver: prepared_mermaid.receiver,
    }
}

/// Default cache root: `$XDG_CACHE_HOME/mdr` or `~/.cache/mdr`.
#[must_use]
pub fn default_cache_dir() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("XDG_CACHE_HOME") {
        return Some(PathBuf::from(dir).join("mdr"));
    }
    env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache").join("mdr"))
}

fn collect_sources(blocks: &[Block], out: &mut BTreeSet<String>) {
    for block in blocks {
        match block {
            Block::Image { src, .. } => {
                out.insert(src.clone());
            }
            Block::Quote { blocks } | Block::Callout { blocks, .. } => {
                collect_sources(blocks, out);
            }
            Block::FootnoteDefinition { blocks, .. } => collect_sources(blocks, out),
            Block::List { items, .. } => collect_list_sources(items, out),
            _ => {}
        }
    }
}

fn collect_list_sources(items: &[ListItem], out: &mut BTreeSet<String>) {
    for item in items {
        collect_sources(&item.blocks, out);
    }
}

fn is_remote(source: &str) -> bool {
    let source = source.trim().to_ascii_lowercase();
    source.starts_with("http://") || source.starts_with("https://") || source.starts_with("data:")
}

fn resolve_path(source: &str, base_dir: Option<&Path>) -> PathBuf {
    let path = PathBuf::from(source);
    if path.is_absolute() {
        return path;
    }
    match base_dir {
        Some(base) => base.join(path),
        None => path,
    }
}

/// Resolve local image paths referenced by a document, for file watching.
#[must_use]
pub fn local_image_paths(document: &Document, base_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut sources = BTreeSet::new();
    collect_sources(&document.blocks, &mut sources);
    sources
        .into_iter()
        .filter(|source| !is_remote(source))
        .map(|source| resolve_path(&source, base_dir))
        .collect()
}

fn caption_for(source: &str) -> String {
    let path = source.split(['?', '#']).next().unwrap_or(source);
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(source)
        .to_string()
}

fn load_local(
    id: u32,
    path: &Path,
    caption: &str,
    max_bytes: u64,
    max_pixels: u64,
) -> Result<ImageAsset> {
    let bytes = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
    if bytes.len() as u64 > max_bytes {
        bail!("image is too large: {}", path.display());
    }

    if svg::is_svg_path(path) || svg::looks_like_svg(&bytes) {
        let (png, pixel_width, pixel_height) = svg::rasterize(&bytes, max_pixels)
            .with_context(|| format!("failed to render {}", path.display()))?;
        return Ok(ImageAsset {
            id,
            source: path.display().to_string(),
            pixel_width,
            pixel_height,
            png,
            caption: caption.to_string(),
        });
    }

    let reader = ImageReader::new(Cursor::new(bytes.as_slice()))
        .with_guessed_format()
        .with_context(|| format!("failed to detect image format for {}", path.display()))?;

    let Some(format) = reader.format() else {
        bail!("unknown image format for {}", path.display());
    };
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif
    ) {
        bail!("unsupported image format for {}", path.display());
    }

    let (width, height) = ImageReader::new(Cursor::new(bytes.as_slice()))
        .with_guessed_format()
        .with_context(|| format!("failed to detect image format for {}", path.display()))?
        .into_dimensions()
        .with_context(|| format!("failed to read dimensions for {}", path.display()))?;
    if width == 0 || height == 0 {
        bail!("empty image {}", path.display());
    }
    if u64::from(width).saturating_mul(u64::from(height)) > max_pixels {
        bail!("image exceeds the pixel limit: {}", path.display());
    }

    let decoded = ImageReader::new(Cursor::new(bytes.as_slice()))
        .with_guessed_format()
        .with_context(|| format!("failed to detect image format for {}", path.display()))?
        .decode()
        .with_context(|| format!("failed to decode {}", path.display()))?;
    let (pixel_width, pixel_height) = (decoded.width(), decoded.height());

    let mut image = decoded;
    if image.width() > MAX_PIXELS || image.height() > MAX_PIXELS {
        image = image.thumbnail(MAX_PIXELS, MAX_PIXELS);
    }
    let png = encode_png(&image)?;

    Ok(ImageAsset {
        id,
        source: path.display().to_string(),
        pixel_width,
        pixel_height,
        png,
        caption: caption.to_string(),
    })
}

fn asset_from_png(id: u32, source: String, caption: String, png: Vec<u8>) -> Result<ImageAsset> {
    let image = image::load_from_memory_with_format(&png, ImageFormat::Png)
        .context("failed to decode cached PNG")?;
    let (pixel_width, pixel_height) = (image.width(), image.height());
    if pixel_width == 0 || pixel_height == 0 {
        bail!("empty cached image");
    }
    Ok(ImageAsset {
        id,
        source,
        pixel_width,
        pixel_height,
        png,
        caption,
    })
}

fn encode_png(image: &DynamicImage) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .context("failed to encode image as PNG")?;
    Ok(bytes)
}

/// Choose a cell box that preserves aspect ratio and stays within the article.
///
/// `cell_width` and `cell_height` are the terminal's pixel metrics. Callers pass
/// `CELL_WIDTH`/`CELL_HEIGHT` when the terminal reports zeros.
#[must_use]
pub fn display_box(
    asset: &ImageAsset,
    max_width: usize,
    max_rows: usize,
    cell_width: u32,
    cell_height: u32,
) -> (usize, usize) {
    let max_width = max_width.max(1);
    let max_rows = max_rows.max(1);
    let cell_width = cell_width.max(1);
    let cell_height = cell_height.max(1);
    let natural_columns = asset
        .pixel_width
        .div_ceil(cell_width)
        .max(1)
        .try_into()
        .unwrap_or(max_width);
    let mut columns = natural_columns.min(max_width).max(1);

    let aspect = f64::from(asset.pixel_height) / f64::from(asset.pixel_width);
    let mut rows =
        (columns as f64 * f64::from(cell_width) / f64::from(cell_height) * aspect).ceil() as usize;

    if rows > max_rows {
        rows = max_rows;
        columns = (rows as f64 * f64::from(cell_height) / f64::from(cell_width) / aspect).floor()
            as usize;
    }

    columns = columns.clamp(1, max_width);
    rows = rows.max(1);
    (columns, rows)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{ImageAsset, MermaidOptions, RemoteConfig, display_box, prepare};
    use crate::doc::parse;

    fn asset(width: u32, height: u32) -> ImageAsset {
        ImageAsset {
            id: 1,
            source: "test.png".to_string(),
            pixel_width: width,
            pixel_height: height,
            png: Vec::new(),
            caption: "test".to_string(),
        }
    }

    #[test]
    fn display_box_preserves_aspect_and_caps_rows() {
        let wide = asset(1600, 900);
        let (columns, rows) = display_box(&wide, 80, 30, 8, 17);
        assert_eq!(columns, 80);
        assert!(rows > 15 && rows <= 30);

        let tall = asset(1000, 4000);
        let (columns, rows) = display_box(&tall, 80, 30, 8, 17);
        assert_eq!(rows, 30);
        assert!(columns < 20);
    }

    #[test]
    fn small_images_keep_their_natural_size() {
        let icon = asset(16, 16);
        let (columns, rows) = display_box(&icon, 80, 30, 8, 17);
        assert_eq!((columns, rows), (2, 1));
    }

    #[test]
    fn prepare_skips_remote_when_network_is_disabled() {
        let document = parse("![alt](https://example.com/a.png)\n");
        let remote = RemoteConfig {
            enabled: false,
            cache_dir: None,
            ..RemoteConfig::default()
        };
        let prepared = prepare(&document, None, true, &remote, &MermaidOptions::default());
        assert!(prepared.images.is_empty());
        assert!(prepared.pending.is_empty());
        assert!(prepared.receiver.is_none());
    }

    #[test]
    fn prepare_skips_missing_local_sources() {
        let document = parse("![alt](missing.png)\n");
        let prepared = prepare(
            &document,
            Some(Path::new(".")),
            true,
            &RemoteConfig::default(),
            &MermaidOptions::default(),
        );
        assert!(prepared.images.is_empty());
    }
}
