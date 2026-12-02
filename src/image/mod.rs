//! Local image resolution, decode, and prescale.

use std::{
    collections::{BTreeSet, HashMap},
    io::Cursor,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use image::{DynamicImage, ImageFormat, ImageReader};

use crate::doc::{Block, Document, ListItem};

/// Fallback cell size when the terminal does not report pixel metrics.
pub const CELL_WIDTH: u32 = 8;
pub const CELL_HEIGHT: u32 = 17;
/// Cap the decoded pixels we keep in memory before transmitting.
pub const MAX_PIXELS: u32 = 2048;

/// A decoded image ready for Kitty transmission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageAsset {
    pub id: u32,
    pub source: PathBuf,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub png: Vec<u8>,
    pub caption: String,
}

/// Images keyed by the Markdown source string.
pub type ImageMap = HashMap<String, ImageAsset>;

/// Load local images referenced by block-level image blocks.
///
/// Remote URLs, inline images, and unreadable files are skipped; the layout
/// falls back to a caption for them.
#[must_use]
pub fn prepare(document: &Document, base_dir: Option<&Path>, enabled: bool) -> ImageMap {
    if !enabled {
        return ImageMap::new();
    }

    let mut sources = BTreeSet::new();
    collect_sources(&document.blocks, &mut sources);

    let mut images = ImageMap::new();
    let mut next_id = 1_u32;
    for source in sources {
        if is_remote(&source) {
            continue;
        }
        let path = resolve_path(&source, base_dir);
        let caption = caption_for(&source);
        if let Ok(asset) = load_local(next_id, &path, &caption) {
            images.insert(source, asset);
            next_id += 1;
        }
    }
    images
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

fn caption_for(source: &str) -> String {
    Path::new(source)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(source)
        .to_string()
}

fn load_local(id: u32, path: &Path, caption: &str) -> Result<ImageAsset> {
    let reader = ImageReader::open(path)
        .with_context(|| format!("failed to open {}", path.display()))?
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

    let decoded = reader
        .decode()
        .with_context(|| format!("failed to decode {}", path.display()))?;
    let (pixel_width, pixel_height) = (decoded.width(), decoded.height());
    if pixel_width == 0 || pixel_height == 0 {
        bail!("empty image {}", path.display());
    }

    let mut image = decoded;
    if image.width() > MAX_PIXELS || image.height() > MAX_PIXELS {
        image = image.thumbnail(MAX_PIXELS, MAX_PIXELS);
    }
    let png = encode_png(&image)?;

    Ok(ImageAsset {
        id,
        source: path.to_path_buf(),
        pixel_width,
        pixel_height,
        png,
        caption: caption.to_string(),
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
    let mut columns = natural_columns.min(max_width).max(10.min(max_width));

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

    use super::{ImageAsset, display_box, prepare};
    use crate::doc::parse;

    fn asset(width: u32, height: u32) -> ImageAsset {
        ImageAsset {
            id: 1,
            source: Path::new("test.png").to_path_buf(),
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
    fn prepare_skips_remote_and_inline_sources() {
        let document = parse("![alt](https://example.com/a.png)\n\n![alt](missing.png)\n");
        let images = prepare(&document, None, true);
        assert!(images.is_empty());
    }
}
