#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    io::{Read, Write},
    net::TcpListener,
    thread::{self, JoinHandle},
    time::Duration,
};

use mdr_cli::{
    doc::parse,
    image::{MermaidOptions, RemoteConfig, RemoteRequest, fetch_remote, prepare},
};
use tempfile::tempdir;

const PNG: &[u8] = include_bytes!("fixtures/pixel.png");
const SVG: &[u8] = include_bytes!("fixtures/icon.svg");

fn serve_once(
    body: &'static [u8],
    content_type: &'static str,
    status: &'static str,
    content_length: Option<usize>,
) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = listener.local_addr().expect("address");
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut request = [0_u8; 2048];
        let _ = stream.read(&mut request);
        let length = content_length.unwrap_or(body.len());
        let header = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
        );
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(body);
        let _ = stream.flush();
    });
    (format!("http://{address}/image.png"), handle)
}

fn remote_config(cache: Option<&std::path::Path>) -> RemoteConfig {
    RemoteConfig {
        enabled: true,
        allow_http: true,
        allow_private_network: true,
        timeout: Duration::from_secs(5),
        max_bytes: 1024 * 1024,
        max_pixels: 64 * 1024 * 1024,
        cache_dir: cache.map(std::path::Path::to_path_buf),
        cache_max_bytes: 1024 * 1024,
    }
}

fn request(source: String) -> RemoteRequest {
    RemoteRequest {
        id: 5,
        source,
        caption: "pixel".to_string(),
    }
}

#[test]
fn fetches_a_remote_png() {
    let (url, server) = serve_once(PNG, "image/png", "200 OK", None);
    let asset = fetch_remote(&request(url), &remote_config(None)).expect("fetch");
    server.join().expect("server");

    assert_eq!((asset.pixel_width, asset.pixel_height), (16, 16));
    assert!(!asset.png.is_empty());
    assert_eq!(asset.id, 5);
}

#[test]
fn caches_remote_images_on_disk() {
    let dir = tempdir().expect("temp dir");
    let (url, server) = serve_once(PNG, "image/png", "200 OK", None);
    let config = remote_config(Some(dir.path()));

    let first = fetch_remote(&request(url.clone()), &config).expect("first fetch");
    server.join().expect("server");
    let second = fetch_remote(&request(url), &config).expect("cached fetch");

    assert_eq!(first.png, second.png);
    assert_eq!((second.pixel_width, second.pixel_height), (16, 16));
}

#[test]
fn fetches_a_remote_svg() {
    let (url, server) = serve_once(SVG, "image/svg+xml", "200 OK", None);
    let asset = fetch_remote(&request(url), &remote_config(None)).expect("fetch svg");
    server.join().expect("server");

    assert!(!asset.png.is_empty());
    assert_eq!(asset.pixel_width, asset.pixel_height * 2);
    assert_eq!(asset.id, 5);
}

#[test]
fn rejects_plain_http_without_opt_in() {
    let config = RemoteConfig {
        allow_http: false,
        cache_dir: None,
        ..remote_config(None)
    };
    let error = fetch_remote(
        &request("http://example.com/image.png".to_string()),
        &config,
    )
    .expect_err("http should be rejected");
    assert!(error.contains("plain HTTP"), "{error}");
}

#[test]
fn rejects_private_network_addresses() {
    let config = RemoteConfig {
        allow_private_network: false,
        cache_dir: None,
        ..remote_config(None)
    };
    let error = fetch_remote(
        &request("http://127.0.0.1:1/image.png".to_string()),
        &config,
    )
    .expect_err("loopback should be rejected");
    assert!(error.contains("private"), "{error}");
}

#[test]
fn rejects_non_image_content_types() {
    let (url, server) = serve_once(PNG, "text/plain", "200 OK", None);
    let error = fetch_remote(&request(url), &remote_config(None)).expect_err("content type");
    server.join().expect("server");
    assert!(error.contains("content type"), "{error}");
}

#[test]
fn rejects_oversized_content_length() {
    static BODY: [u8; 128] = [0; 128];
    let (url, server) = serve_once(&BODY, "image/png", "200 OK", None);
    let config = RemoteConfig {
        max_bytes: 16,
        cache_dir: None,
        ..remote_config(None)
    };
    let error = fetch_remote(&request(url), &config).expect_err("size limit");
    server.join().expect("server");
    assert!(error.contains("too large"), "{error}");
}

#[test]
fn prepare_schedules_background_remote_fetch() {
    let (url, server) = serve_once(PNG, "image/png", "200 OK", None);
    let document = parse(&format!("![pixel]({url})\n"));
    let prepared = prepare(
        &document,
        None,
        true,
        &remote_config(None),
        &MermaidOptions::default(),
    );

    assert!(prepared.images.is_empty());
    assert!(prepared.pending.contains(&url));
    let receiver = prepared.receiver.expect("receiver");
    let result = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("remote result");
    server.join().expect("server");

    assert_eq!(result.source, url);
    let asset = result.result.expect("asset");
    assert_eq!((asset.pixel_width, asset.pixel_height), (16, 16));
    assert_eq!(asset.id, 1);
}

#[test]
#[ignore = "requires network access"]
fn fetches_a_real_https_jpeg() {
    let config = RemoteConfig {
        cache_dir: None,
        ..RemoteConfig::default()
    };
    let asset = fetch_remote(
        &request(
            "https://raw.githubusercontent.com/Codecademy/docs/main/media/codey.jpg".to_string(),
        ),
        &config,
    )
    .expect("fetch Codecademy JPEG");
    assert!(asset.pixel_width > 0);
    assert!(asset.pixel_height > 0);
    assert!(!asset.png.is_empty());
}
