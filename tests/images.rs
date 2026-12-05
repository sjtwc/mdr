#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{fs, path::Path};

use mdr_cli::{
    doc::parse,
    image::{MermaidOptions, RemoteConfig, local_image_paths, prepare},
};
use tempfile::tempdir;

fn offline() -> RemoteConfig {
    RemoteConfig {
        enabled: false,
        cache_dir: None,
        ..RemoteConfig::default()
    }
}

#[test]
fn prepares_a_local_png_next_to_the_document() {
    let dir = tempdir().expect("temp dir");
    fs::write(
        dir.path().join("pixel.png"),
        include_bytes!("fixtures/pixel.png"),
    )
    .expect("write fixture");

    let document = parse("![Pixel](pixel.png)\n");
    let prepared = prepare(
        &document,
        Some(dir.path()),
        true,
        &offline(),
        &MermaidOptions::default(),
    );
    let asset = prepared.images.get("pixel.png").expect("image loaded");

    assert_eq!((asset.pixel_width, asset.pixel_height), (16, 16));
    assert!(!asset.png.is_empty());
    assert_eq!(asset.caption, "pixel.png");
    assert_eq!(asset.id, 1);
    assert!(prepared.pending.is_empty());
}

#[test]
fn prepares_a_local_svg() {
    let dir = tempdir().expect("temp dir");
    fs::write(
        dir.path().join("icon.svg"),
        include_bytes!("fixtures/icon.svg"),
    )
    .expect("write fixture");

    let document = parse("![Icon](icon.svg)\n");
    let prepared = prepare(
        &document,
        Some(dir.path()),
        true,
        &offline(),
        &MermaidOptions::default(),
    );
    let asset = prepared.images.get("icon.svg").expect("image loaded");

    assert!(!asset.png.is_empty());
    assert_eq!(asset.pixel_width, asset.pixel_height * 2);
}

#[test]
fn missing_and_offline_remote_images_are_skipped() {
    let document = parse("![Remote](https://example.com/a.png)\n\n![Missing](nope.png)\n");
    let prepared = prepare(
        &document,
        Some(Path::new(".")),
        true,
        &offline(),
        &MermaidOptions::default(),
    );
    assert!(prepared.images.is_empty());
    assert!(prepared.pending.is_empty());
    assert!(prepared.receiver.is_none());
}

#[test]
fn corrupt_images_are_skipped() {
    let dir = tempdir().expect("temp dir");
    fs::write(dir.path().join("bad.png"), b"not a png").expect("write corrupt image");

    let document = parse("![Bad](bad.png)\n");
    let prepared = prepare(
        &document,
        Some(dir.path()),
        true,
        &offline(),
        &MermaidOptions::default(),
    );
    assert!(prepared.images.is_empty());
    assert!(prepared.pending.is_empty());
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
    assert!(
        prepare(
            &document,
            Some(dir.path()),
            false,
            &offline(),
            &MermaidOptions::default(),
        )
        .images
        .is_empty()
    );
}

#[test]
fn local_image_paths_resolve_relative_sources_and_skip_remote() {
    let document =
        parse("![A](a.png)\n\n![Remote](https://example.com/b.png)\n\n![Absolute](/tmp/c.png)\n");
    let paths = local_image_paths(&document, Some(Path::new("/base")));

    assert_eq!(paths.len(), 2);
    assert!(paths.contains(&std::path::PathBuf::from("/base/a.png")));
    assert!(paths.contains(&std::path::PathBuf::from("/tmp/c.png")));
}
