use std::{
    collections::VecDeque,
    fs,
    io::Cursor,
    net::{IpAddr, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};

use image::{ImageFormat, ImageReader};
use sha2::{Digest, Sha256};
use ureq::Agent;
use url::{Host, Url};

use super::{ImageAsset, MAX_PIXELS, asset_from_png, encode_png, svg};
use crate::VERSION;

/// Policy for remote image fetching.
#[derive(Debug, Clone)]
pub struct RemoteConfig {
    pub enabled: bool,
    pub allow_http: bool,
    pub allow_private_network: bool,
    pub timeout: Duration,
    pub max_bytes: u64,
    pub max_pixels: u64,
    pub cache_dir: Option<PathBuf>,
    pub cache_max_bytes: u64,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_http: false,
            allow_private_network: false,
            timeout: Duration::from_secs(10),
            max_bytes: 10 * 1024 * 1024,
            max_pixels: 64 * 1024 * 1024,
            cache_dir: crate::image::default_cache_dir(),
            cache_max_bytes: 256 * 1024 * 1024,
        }
    }
}

/// A remote image waiting to be fetched.
#[derive(Debug, Clone)]
pub struct RemoteRequest {
    pub id: u32,
    pub source: String,
    pub caption: String,
}

/// The outcome of one background fetch.
#[derive(Debug)]
pub struct RemoteResult {
    pub source: String,
    pub result: Result<ImageAsset, String>,
}

/// Start a small worker pool and return a channel of results.
#[must_use]
pub fn start_remote(requests: Vec<RemoteRequest>, config: RemoteConfig) -> Receiver<RemoteResult> {
    let (sender, receiver) = mpsc::channel();
    if requests.is_empty() {
        drop(sender);
        return receiver;
    }

    let queue = Arc::new(Mutex::new(VecDeque::from(requests)));
    let workers = queue
        .lock()
        .map(|queue| queue.len().clamp(1, 3))
        .unwrap_or(1);

    for _ in 0..workers {
        let queue = Arc::clone(&queue);
        let sender = sender.clone();
        let config = config.clone();
        thread::spawn(move || worker(queue, sender, config));
    }

    drop(sender);
    receiver
}

fn worker(
    queue: Arc<Mutex<VecDeque<RemoteRequest>>>,
    sender: Sender<RemoteResult>,
    config: RemoteConfig,
) {
    loop {
        let request = match queue.lock() {
            Ok(mut queue) => queue.pop_front(),
            Err(_) => None,
        };
        let Some(request) = request else {
            break;
        };
        let result = fetch_remote(&request, &config);
        let output = RemoteResult {
            source: request.source,
            result,
        };
        if sender.send(output).is_err() {
            break;
        }
    }
}

/// Fetch, validate, decode, and cache one remote image.
///
/// Errors are strings so they can cross the worker channel without losing the
/// user-facing reason.
pub fn fetch_remote(request: &RemoteRequest, config: &RemoteConfig) -> Result<ImageAsset, String> {
    if let Some(asset) = load_cached(request.id, &request.source, &request.caption, config) {
        return Ok(asset);
    }

    let url = Url::parse(&request.source).map_err(|error| format!("invalid image URL: {error}"))?;
    validate_url(&url, config)?;

    let agent: Agent = Agent::config_builder()
        .timeout_global(Some(config.timeout))
        .max_redirects(3)
        .build()
        .into();

    let mut response = agent
        .get(url.as_str())
        .header("User-Agent", format!("mdr/{VERSION}"))
        .header("Accept", "image/png,image/jpeg,image/webp,image/gif;q=0.9")
        .call()
        .map_err(|error| format!("request failed: {error}"))?;

    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }

    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !mime.is_empty() && !allowed_mime(&mime) {
        return Err(format!("unsupported content type: {mime}"));
    }

    if let Some(length) = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
    {
        if length > config.max_bytes {
            return Err("image is too large".to_string());
        }
    }

    let bytes = response
        .body_mut()
        .with_config()
        .limit(config.max_bytes.saturating_add(1))
        .read_to_vec()
        .map_err(|error| format!("failed to read image body: {error}"))?;
    if bytes.len() as u64 > config.max_bytes {
        return Err("image is too large".to_string());
    }

    let asset = decode_remote(request, &bytes, &mime, config.max_pixels)?;

    if let Some(dir) = &config.cache_dir {
        write_cache(dir, &request.source, &asset.png, config.cache_max_bytes);
    }

    Ok(asset)
}

fn decode_remote(
    request: &RemoteRequest,
    bytes: &[u8],
    mime: &str,
    max_pixels: u64,
) -> Result<ImageAsset, String> {
    if !mime.is_empty() && !allowed_mime(mime) {
        return Err(format!("unsupported content type: {mime}"));
    }

    if mime == "image/svg+xml" || svg::looks_like_svg(bytes) {
        let (png, width, height) = svg::rasterize(bytes, max_pixels)
            .map_err(|error| format!("failed to render SVG: {error:#}"))?;
        return Ok(ImageAsset {
            id: request.id,
            source: request.source.clone(),
            pixel_width: width,
            pixel_height: height,
            png,
            caption: request.caption.clone(),
        });
    }

    // Content-Type is not trustworthy for extensionless or mislabeled URLs
    // (for example a `.jpg` URL can actually serve PNG bytes). Sniff the magic
    // and require it to be one of the formats we support.
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| format!("failed to detect image format: {error}"))?;
    let Some(guessed) = reader.format() else {
        return Err("unknown image format".to_string());
    };
    if !matches!(
        guessed,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif
    ) {
        return Err("unsupported image format".to_string());
    }

    let (width, height) = reader
        .into_dimensions()
        .map_err(|error| format!("failed to read image dimensions: {error}"))?;
    if width == 0 || height == 0 {
        return Err("empty image".to_string());
    }
    if u64::from(width).saturating_mul(u64::from(height)) > max_pixels {
        return Err("image exceeds the pixel limit".to_string());
    }

    let mut image = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| format!("failed to detect image format: {error}"))?
        .decode()
        .map_err(|error| format!("failed to decode image: {error}"))?;
    if image.width() > MAX_PIXELS || image.height() > MAX_PIXELS {
        image = image.thumbnail(MAX_PIXELS, MAX_PIXELS);
    }
    let png = encode_png(&image).map_err(|error| format!("failed to encode image: {error:#}"))?;

    Ok(ImageAsset {
        id: request.id,
        source: request.source.clone(),
        pixel_width: width,
        pixel_height: height,
        png,
        caption: request.caption.clone(),
    })
}

fn validate_url(url: &Url, config: &RemoteConfig) -> Result<(), String> {
    match url.scheme() {
        "https" => {}
        "http" if config.allow_http => {}
        "http" => return Err("plain HTTP images are disabled; use --allow-http".to_string()),
        other => return Err(format!("unsupported URL scheme: {other}")),
    }

    if !config.allow_private_network {
        check_host(url)?;
    }
    Ok(())
}

fn check_host(url: &Url) -> Result<(), String> {
    let Some(host) = url.host() else {
        return Err("image URL has no host".to_string());
    };

    match host {
        Host::Ipv4(ip) => ensure_public(IpAddr::V4(ip)),
        Host::Ipv6(ip) => ensure_public(IpAddr::V6(ip)),
        Host::Domain(domain) => {
            let lower = domain.to_ascii_lowercase();
            if lower == "localhost" || lower.ends_with(".localhost") || lower.ends_with(".local") {
                return Err(format!("refusing private host: {domain}"));
            }

            let port = url.port_or_known_default().unwrap_or(443);
            let addresses = (domain, port)
                .to_socket_addrs()
                .map_err(|error| format!("failed to resolve {domain}: {error}"))?;
            let mut found = false;
            for address in addresses {
                found = true;
                ensure_public(address.ip())?;
            }
            if !found {
                return Err(format!("no addresses for {domain}"));
            }
            Ok(())
        }
    }
}

fn ensure_public(ip: IpAddr) -> Result<(), String> {
    let blocked = match ip {
        IpAddr::V4(ip) => {
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || is_documentation_v4(ip)
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.octets()[0] == 0
                || ip.octets()[0] >= 240
        }
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return ensure_public(IpAddr::V4(mapped));
            }
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || is_documentation_v6(ip)
        }
    };

    if blocked {
        Err(format!("refusing private or special-use address: {ip}"))
    } else {
        Ok(())
    }
}

fn is_documentation_v4(ip: std::net::Ipv4Addr) -> bool {
    let octets = ip.octets();
    (octets[0] == 192 && octets[1] == 0 && octets[2] == 2)
        || (octets[0] == 198 && octets[1] == 51 && octets[2] == 100)
        || (octets[0] == 203 && octets[1] == 0 && octets[2] == 113)
}

fn is_documentation_v6(ip: std::net::Ipv6Addr) -> bool {
    let segments = ip.segments();
    segments[0] == 0x2001 && segments[1] == 0x0db8
}

fn allowed_mime(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/jpg" | "image/webp" | "image/gif" | "image/svg+xml"
    )
}

pub(super) fn load_cached(
    id: u32,
    source: &str,
    caption: &str,
    config: &RemoteConfig,
) -> Option<ImageAsset> {
    let dir = config.cache_dir.as_ref()?;
    let path = cache_path(dir, source);
    let bytes = fs::read(&path).ok()?;
    match asset_from_png(id, source.to_string(), caption.to_string(), bytes) {
        Ok(asset) => Some(asset),
        Err(_) => {
            let _ = fs::remove_file(path);
            None
        }
    }
}

fn cache_path(dir: &Path, source: &str) -> PathBuf {
    let digest = Sha256::digest(source.as_bytes());
    let mut key = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(key, "{byte:02x}");
    }
    dir.join("remote").join(format!("{key}.png"))
}

fn write_cache(dir: &Path, source: &str, png: &[u8], max_bytes: u64) {
    if max_bytes == 0 {
        return;
    }

    let path = cache_path(dir, source);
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

#[cfg(test)]
mod tests {
    use std::{net::IpAddr, time::Duration};

    use super::{RemoteConfig, RemoteRequest, allowed_mime, decode_remote, ensure_public};
    use crate::image::MAX_PIXELS;

    fn request() -> RemoteRequest {
        RemoteRequest {
            id: 7,
            source: "https://example.com/image.png".to_string(),
            caption: "image".to_string(),
        }
    }

    #[test]
    fn rejects_private_ips() {
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.1.1",
            "::1",
            "fc00::1",
            "fe80::1",
        ] {
            let ip: IpAddr = ip.parse().expect("ip");
            assert!(ensure_public(ip).is_err(), "{ip} should be blocked");
        }
        assert!(ensure_public("1.1.1.1".parse().expect("ip")).is_ok());
    }

    #[test]
    fn mime_allowlist_is_strict() {
        assert!(allowed_mime("image/png"));
        assert!(allowed_mime("image/jpeg"));
        assert!(allowed_mime("image/webp"));
        assert!(allowed_mime("image/gif"));
        assert!(!allowed_mime("text/html"));
        assert!(allowed_mime("image/svg+xml"));
    }

    #[test]
    fn decodes_fixture_png() {
        let bytes = include_bytes!("../../tests/fixtures/pixel.png");
        let asset =
            decode_remote(&request(), bytes, "image/png", 64 * 1024 * 1024).expect("decode");
        assert_eq!((asset.pixel_width, asset.pixel_height), (16, 16));
        assert!(!asset.png.is_empty());
        assert_eq!(asset.id, 7);
    }

    #[test]
    fn sniffs_png_when_content_type_says_jpeg() {
        let bytes = include_bytes!("../../tests/fixtures/pixel.png");
        let asset =
            decode_remote(&request(), bytes, "image/jpeg", 64 * 1024 * 1024).expect("decode");
        assert_eq!((asset.pixel_width, asset.pixel_height), (16, 16));
    }

    #[test]
    fn config_defaults_are_bounded() {
        let config = RemoteConfig {
            cache_dir: None,
            ..RemoteConfig::default()
        };
        assert!(config.enabled);
        assert!(!config.allow_http);
        assert!(!config.allow_private_network);
        assert_eq!(config.timeout, Duration::from_secs(10));
        assert!(config.max_pixels >= u64::from(MAX_PIXELS));
    }
}
