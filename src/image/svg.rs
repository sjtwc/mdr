use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result, bail};

use super::MAX_PIXELS;

/// Rasterize SVG bytes to PNG.
///
/// External resources are disabled by leaving `resources_dir` unset. The
/// renderer never performs network I/O, so remote SVG references are ignored.
pub(super) fn rasterize(svg: &[u8], max_pixels: u64) -> Result<(Vec<u8>, u32, u32)> {
    let options = options();
    let tree = resvg::usvg::Tree::from_data(svg, &options).context("failed to parse SVG image")?;

    let size = tree.size();
    let width = size.width();
    let height = size.height();
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        bail!("SVG image has no usable size");
    }

    let pixels = f64::from(width) * f64::from(height);
    if !pixels.is_finite() || pixels <= 0.0 || pixels > max_pixels as f64 {
        bail!("SVG image exceeds the pixel limit");
    }

    let max_dimension = width.max(height);
    let scale = (max_pixels as f64 / pixels)
        .sqrt()
        .min(2.0)
        .min(f64::from(MAX_PIXELS) / f64::from(max_dimension))
        .max(0.01) as f32;
    let target_width = ((width * scale).ceil() as u32).max(1);
    let target_height = ((height * scale).ceil() as u32).max(1);

    let mut pixmap = resvg::tiny_skia::Pixmap::new(target_width, target_height)
        .context("failed to allocate SVG bitmap")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );

    let png = pixmap.encode_png().context("failed to encode SVG as PNG")?;
    Ok((png, target_width, target_height))
}

/// Detect SVG content without parsing the whole document.
pub(super) fn looks_like_svg(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return true;
    }
    let head = &bytes[..bytes.len().min(4096)];
    let text = String::from_utf8_lossy(head)
        .trim_start()
        .to_ascii_lowercase();
    text.starts_with("<svg") || (text.starts_with("<?xml") && text.contains("<svg"))
}

pub(super) fn is_svg_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("svg") || extension.eq_ignore_ascii_case("svgz")
        })
}

fn options() -> resvg::usvg::Options<'static> {
    static FONTDB: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    let fontdb = FONTDB.get_or_init(|| {
        let mut database = resvg::usvg::fontdb::Database::new();
        database.load_system_fonts();
        Arc::new(database)
    });

    resvg::usvg::Options {
        fontdb: Arc::clone(fontdb),
        resources_dir: None,
        ..resvg::usvg::Options::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{looks_like_svg, rasterize};

    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="16"><rect width="32" height="16" fill="#ff0000"/></svg>"##;

    #[test]
    fn detects_and_rasterizes_svg() {
        assert!(looks_like_svg(SVG.as_bytes()));
        let (png, width, height) = rasterize(SVG.as_bytes(), 64 * 1024 * 1024).expect("raster");
        assert!(!png.is_empty());
        assert_eq!(width * 2, height * 4);
    }

    #[test]
    fn rejects_empty_svg() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="0"/>"##;
        assert!(rasterize(svg.as_bytes(), 64 * 1024 * 1024).is_err());
    }
}
