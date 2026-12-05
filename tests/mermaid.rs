#![allow(clippy::unwrap_used, clippy::expect_used)]
#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use mdr_cli::{
    doc::parse,
    image::{self, MermaidOptions, MermaidResult, MermaidState, RemoteConfig},
};
use tempfile::tempdir;

fn offline_remote() -> RemoteConfig {
    RemoteConfig {
        enabled: false,
        cache_dir: None,
        ..RemoteConfig::default()
    }
}

fn script(dir: &Path, fixture: &Path, marker: &Path, fail: bool) -> PathBuf {
    let path = dir.join(if fail {
        "fail-mermaid.sh"
    } else {
        "fake-mermaid.sh"
    });
    let body = if fail {
        "#!/bin/sh\nexit 1\n".to_string()
    } else {
        format!(
            "#!/bin/sh\nout=\"\"\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    -o) out=\"$2\"; shift 2 ;;\n    *) shift ;;\n  esac\ndone\necho run >> '{}'\ncp '{}' \"$out\"\n",
            marker.display(),
            fixture.display()
        )
    };
    fs::write(&path, body).expect("write renderer");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod renderer");
    path
}

fn document() -> mdr_cli::doc::Document {
    parse("```mermaid\ngraph TD; A-->B;\n```\n\nAfter\n")
}

#[test]
fn renders_a_mermaid_block_and_uses_the_disk_cache() {
    let dir = tempdir().expect("temp dir");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pixel.png");
    let marker = dir.path().join("runs");
    let renderer = script(dir.path(), &fixture, &marker, false);
    let cache = dir.path().join("cache");
    let options = MermaidOptions {
        command: Some(renderer.display().to_string()),
        cache_dir: Some(cache.clone()),
        cache_max_bytes: 1024 * 1024,
        timeout: Duration::from_secs(5),
        dark: true,
        max_pixels: 64 * 1024 * 1024,
    };

    let prepared = image::prepare(&document(), None, true, &offline_remote(), &options);
    assert_eq!(prepared.mermaid.len(), 1);
    assert!(
        prepared
            .mermaid
            .values()
            .any(|state| matches!(state, MermaidState::Pending))
    );
    let receiver = prepared.mermaid_receiver.expect("receiver");
    let MermaidResult { key, result } = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("mermaid result");
    let asset = result.expect("mermaid asset");
    assert!(!asset.png.is_empty());
    assert!(marker.exists(), "renderer was not invoked");
    assert!(
        cache.join("mermaid").exists(),
        "cache directory was not created"
    );

    let prepared = image::prepare(&document(), None, true, &offline_remote(), &options);
    assert!(prepared.mermaid_receiver.is_none());
    assert!(matches!(
        prepared.mermaid.get(&key),
        Some(MermaidState::Ready)
    ));
    assert!(prepared.images.contains_key(&key));
    assert_eq!(
        fs::read_to_string(&marker).expect("marker").lines().count(),
        1,
        "cached diagram should not invoke the renderer again"
    );
}

#[test]
fn failed_rendering_is_reported() {
    let dir = tempdir().expect("temp dir");
    let marker = dir.path().join("runs");
    let renderer = script(dir.path(), Path::new("unused"), &marker, true);
    let options = MermaidOptions {
        command: Some(renderer.display().to_string()),
        cache_dir: None,
        cache_max_bytes: 0,
        timeout: Duration::from_secs(5),
        dark: true,
        max_pixels: 64 * 1024 * 1024,
    };

    let prepared = image::prepare(&document(), None, true, &offline_remote(), &options);
    let receiver = prepared.mermaid_receiver.expect("receiver");
    let MermaidResult { result, .. } = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("mermaid result");
    assert!(result.is_err());
}
