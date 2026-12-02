#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{fs, path::Path};

use mdr_cli::{doc::parse, image::prepare};
use tempfile::tempdir;

#[test]
fn prepares_a_local_png_next_to_the_document() {
    let dir = tempdir().expect("temp dir");
    fs::write(
        dir.path().join("pixel.png"),
        include_bytes!("fixtures/pixel.png"),
    )
    .expect("write fixture");

    let document = parse("![Pixel](pixel.png)\n");
    let images = prepare(&document, Some(dir.path()), true);
    let asset = images.get("pixel.png").expect("image loaded");

    assert_eq!((asset.pixel_width, asset.pixel_height), (16, 16));
    assert!(!asset.png.is_empty());
    assert_eq!(asset.caption, "pixel.png");
    assert_eq!(asset.id, 1);
}

#[test]
fn missing_and_remote_images_are_skipped() {
    let document = parse("![Remote](https://example.com/a.png)\n\n![Missing](nope.png)\n");
    let images = prepare(&document, Some(Path::new(".")), true);
    assert!(images.is_empty());
}

#[test]
fn images_are_disabled_when_requested() {
    let dir = tempdir().expect("temp dir");
    fs::write(
        dir.path().join("pixel.png"),
        include_bytes!("fixtures/pixel.png"),
    )
    .expect("write fixture");
    let document = parse("![Pixel](pixel.png)\n");
    assert!(prepare(&document, Some(dir.path()), false).is_empty());
}
