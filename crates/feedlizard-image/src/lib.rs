use futures_util::StreamExt;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, imageops::FilterType};
use reqwest::Client;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::{
    error::Error,
    fmt, fs,
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::task::spawn_blocking;
use url::Url;

pub const MAX_DOWNLOAD_BYTES: usize = 12 * 1024 * 1024;
pub const MAX_SOURCE_PIXELS: u64 = 40_000_000;
pub const MAX_DISK_CACHE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fit {
    Cover,
    Contain,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Request {
    pub url: String,
    pub width: u32,
    pub height: u32,
    pub fit: Fit,
}

#[derive(Debug)]
pub struct DecodedImage {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    InvalidUrl,
    Network(String),
    HttpStatus(u16),
    TooLarge,
    Unsupported,
    Cache(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl => write!(formatter, "invalid image URL"),
            Self::Network(value) => write!(formatter, "image request failed: {value}"),
            Self::HttpStatus(status) => write!(formatter, "image request returned HTTP {status}"),
            Self::TooLarge => write!(formatter, "image exceeds safety limits"),
            Self::Unsupported => write!(formatter, "unsupported image"),
            Self::Cache(value) => write!(formatter, "image cache failed: {value}"),
        }
    }
}

impl Error for ImageError {}

#[derive(Clone)]
pub struct ImageLoader {
    client: Client,
    cache: Arc<DiskCache>,
}

impl ImageLoader {
    pub fn new(cache_directory: PathBuf) -> Result<Self, ImageError> {
        Self::new_with_timeout(cache_directory, Duration::from_secs(25))
    }

    pub fn new_with_timeout(
        cache_directory: PathBuf,
        timeout: Duration,
    ) -> Result<Self, ImageError> {
        let client = Client::builder()
            .user_agent("FeedLizard/0.1 (Linux; image fetch)")
            .https_only(false)
            .redirect(reqwest::redirect::Policy::limited(5))
            .connect_timeout(timeout.min(Duration::from_secs(10)))
            .timeout(timeout)
            .build()
            .map_err(|error| ImageError::Network(error.to_string()))?;
        Ok(Self {
            client,
            cache: Arc::new(DiskCache::new(cache_directory)),
        })
    }

    pub async fn load(&self, request: &Request) -> Result<DecodedImage, ImageError> {
        validate_request(request)?;
        let path = self.cache.directory.join(cache_name(&request.url));
        let cached_path = path.clone();
        let cache = Arc::clone(&self.cache);
        let cached_request = request.clone();
        let hit = spawn_blocking(move || read_cached(&cache, &cached_path, &cached_request))
            .await
            .map_err(|error| ImageError::Cache(error.to_string()))?;
        if let Some(image) = hit {
            return Ok(image);
        }

        let bytes = self.download(&request.url).await?;
        let cache = Arc::clone(&self.cache);
        let request = request.clone();
        spawn_blocking(move || {
            let image = cache.prepare(&bytes, &request)?;
            // A full disk or a read-only cache should not hide a valid image.
            let _ = cache.save(&path, &bytes);
            Ok(image)
        })
        .await
        .map_err(|error| ImageError::Cache(error.to_string()))?
    }

    async fn download(&self, url: &str) -> Result<Vec<u8>, ImageError> {
        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|error| ImageError::Network(error.to_string()))?;
        if !response.status().is_success() {
            return Err(ImageError::HttpStatus(response.status().as_u16()));
        }
        if response
            .content_length()
            .is_some_and(|size| size > MAX_DOWNLOAD_BYTES as u64)
        {
            return Err(ImageError::TooLarge);
        }
        let mut output = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| ImageError::Network(error.to_string()))?;
            if output.len().saturating_add(chunk.len()) > MAX_DOWNLOAD_BYTES {
                return Err(ImageError::TooLarge);
            }
            output.extend_from_slice(&chunk);
        }
        Ok(output)
    }
}

fn read_cached(cache: &DiskCache, path: &Path, request: &Request) -> Option<DecodedImage> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_DOWNLOAD_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_DOWNLOAD_BYTES {
        return None;
    }
    // Corrupt entries from previous versions get replaced after a good fetch.
    cache.prepare(&bytes, request).ok()
}

struct DiskCache {
    directory: PathBuf,
    remaining: Mutex<u64>,
}

impl DiskCache {
    fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            remaining: Mutex::new(0),
        }
    }

    // A new session can reuse the final crop without decoding a multi-megapixel
    // original. Key by content so a replaced original cannot serve stale art.
    fn prepare(&self, bytes: &[u8], request: &Request) -> Result<DecodedImage, ImageError> {
        if request.fit != Fit::Cover || request.width > 640 || request.height > 640 {
            return decode(bytes, request);
        }
        let name = format!(
            "preview-v1-{}x{}-{}",
            request.width,
            request.height,
            hashed_name(bytes)
        );
        let path = self.directory.join(name);
        if let Some(image) = read_preview(&path, request) {
            return Ok(image);
        }

        let image = decode(bytes, request)?;
        let mut entry = Vec::with_capacity(image.rgba.len() + 32);
        entry.extend_from_slice(&Sha256::digest(&image.rgba));
        entry.extend_from_slice(&image.rgba);
        let _ = self.save(&path, &entry);
        Ok(image)
    }

    fn is_preview(path: &Path) -> bool {
        path.file_name()
            .is_some_and(|name| name.as_encoded_bytes().starts_with(b"preview-"))
    }

    fn save(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(&self.directory)?;
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let temporary = path.with_extension(format!("{}.{}.part", std::process::id(), serial));
        let mut file = fs::File::create_new(&temporary)?;
        let result = file.write_all(bytes).and_then(|()| {
            // All downloads for this cache share one budget. Only scan on
            // first use or after consuming the space reserved at the last trim.
            let size = bytes.len() as u64;
            let mut remaining = self.remaining.lock().expect("cache space lock");
            if *remaining < size {
                *remaining = self.make_space(size, Self::is_preview(path))?;
            }
            fs::rename(&temporary, path)?;
            *remaining -= size;
            Ok(())
        });
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }

    fn make_space(&self, needed: u64, previews_only: bool) -> io::Result<u64> {
        let mut entries = Vec::new();
        let mut total = 0_u64;
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_none_or(|value| value != "image") {
                continue;
            }
            let metadata = entry.metadata()?;
            if !metadata.is_file() {
                continue;
            }
            total = total.saturating_add(metadata.len());
            let preview = Self::is_preview(&path);
            if previews_only && !preview {
                continue;
            }
            entries.push((
                !preview,
                metadata.modified().unwrap_or(std::time::UNIX_EPOCH),
                metadata.len(),
                path,
            ));
        }
        if total.saturating_add(needed) > MAX_DISK_CACHE_BYTES {
            // Prepared previews share the same byte budget. Reclaim them
            // before evicting any originals used by the offline reader.
            entries.sort_unstable_by_key(|entry| (entry.0, entry.1));
            for (_, _, size, path) in entries {
                if total <= MAX_DISK_CACHE_BYTES * 7 / 8 {
                    break;
                }
                if fs::remove_file(path).is_ok() {
                    total = total.saturating_sub(size);
                }
            }
        }
        let remaining = MAX_DISK_CACHE_BYTES.saturating_sub(total);
        if remaining < needed {
            return Err(io::Error::other("could not free image cache space"));
        }
        Ok(remaining)
    }
}

fn validate_request(request: &Request) -> Result<(), ImageError> {
    let url = Url::parse(&request.url).map_err(|_| ImageError::InvalidUrl)?;
    if !matches!(url.scheme(), "http" | "https") || request.width == 0 || request.height == 0 {
        return Err(ImageError::InvalidUrl);
    }
    Ok(())
}

fn decode(bytes: &[u8], request: &Request) -> Result<DecodedImage, ImageError> {
    let format = image::guess_format(bytes).map_err(|_| ImageError::Unsupported)?;
    if !matches!(
        format,
        ImageFormat::Avif
            | ImageFormat::Gif
            | ImageFormat::Ico
            | ImageFormat::Jpeg
            | ImageFormat::Png
            | ImageFormat::WebP
    ) {
        return Err(ImageError::Unsupported);
    }
    let decoder = ImageReader::with_format(Cursor::new(bytes), format)
        .into_decoder()
        .map_err(|_| ImageError::Unsupported)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(ImageError::Unsupported);
    }
    if u64::from(width) * u64::from(height) > MAX_SOURCE_PIXELS
        || u64::from(request.width) * u64::from(request.height) > MAX_SOURCE_PIXELS
    {
        return Err(ImageError::TooLarge);
    }
    let image = DynamicImage::from_decoder(decoder).map_err(|_| ImageError::Unsupported)?;
    let resized = match request.fit {
        Fit::Cover => cover(image, request.width, request.height),
        Fit::Contain if width <= request.width && height <= request.height => image,
        Fit::Contain => image.resize(request.width, request.height, FilterType::Lanczos3),
    };
    let rgba = resized.into_rgba8();
    Ok(DecodedImage {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

fn cover(image: DynamicImage, width: u32, height: u32) -> DynamicImage {
    // Crop first so even very tall or wide artwork has a bounded resize.
    let source_width = image.width();
    let source_height = image.height();
    let crop_width = (u64::from(source_height) * u64::from(width) / u64::from(height))
        .clamp(1, u64::from(source_width)) as u32;
    let crop_height = (u64::from(source_width) * u64::from(height) / u64::from(width))
        .clamp(1, u64::from(source_height)) as u32;
    let cropped = if (crop_width, crop_height) == (source_width, source_height) {
        image
    } else {
        image.crop_imm(
            (source_width - crop_width) / 2,
            (source_height - crop_height) / 2,
            crop_width,
            crop_height,
        )
    };
    cropped.resize_exact(width, height, FilterType::Triangle)
}

fn read_preview(path: &Path, request: &Request) -> Option<DecodedImage> {
    let mut file = fs::File::open(path).ok()?;
    let size = request.width as usize * request.height as usize * 4;
    if file.metadata().ok()?.len() != (size + 32) as u64 {
        return None;
    }
    let mut checksum = [0; 32];
    file.read_exact(&mut checksum).ok()?;
    let mut rgba = vec![0; size];
    file.read_exact(&mut rgba).ok()?;
    if Sha256::digest(&rgba)[..] != checksum {
        return None;
    }
    Some(DecodedImage {
        width: request.width,
        height: request.height,
        rgba,
    })
}

/// Read the original encoded bytes only. Never fall back to a thumbnail
/// or another network request when the cache has been cleared.
pub fn cached_original(directory: &Path, url: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(directory.join(cache_name(url)))
        .ok()?
        .take(MAX_DOWNLOAD_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_DOWNLOAD_BYTES {
        return None;
    }
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    (w > 0 && h > 0 && u64::from(w) * u64::from(h) <= MAX_SOURCE_PIXELS).then_some(bytes)
}

fn cache_name(url: &str) -> String {
    hashed_name(url.as_bytes())
}

fn hashed_name(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut name = String::with_capacity(digest.len() * 2 + ".image".len());
    for byte in digest {
        write!(&mut name, "{byte:02x}").expect("writing to a String cannot fail");
    }
    name.push_str(".image");
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_urls_and_dimensions() {
        let valid = Request {
            url: "https://example.com/image.png".into(),
            width: 100,
            height: 80,
            fit: Fit::Cover,
        };
        assert_eq!(validate_request(&valid), Ok(()));
        assert_eq!(
            validate_request(&Request {
                url: "file:///tmp/no".into(),
                ..valid
            }),
            Err(ImageError::InvalidUrl)
        );
    }

    #[test]
    fn cache_names_are_stable_and_hide_urls() {
        let name = cache_name("https://example.com/private-topic.jpg");
        assert_eq!(
            name,
            "8855b87882ce33fcaa6edb7b52e2d10e6a992c9fc4d2d27ce26b0cc57a71a23b.image"
        );
        assert!(!name.contains("private"));
    }

    #[test]
    fn decodes_and_resizes_without_network() {
        let source = DynamicImage::new_rgb8(400, 200);
        let mut bytes = std::io::Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let image = decode(
            &bytes.into_inner(),
            &Request {
                url: "https://example.com/a.png".into(),
                width: 80,
                height: 60,
                fit: Fit::Cover,
            },
        )
        .unwrap();
        assert_eq!((image.width, image.height), (80, 60));
        assert_eq!(image.rgba.len(), 80 * 60 * 4);
    }

    #[test]
    fn trims_old_artwork_in_batches_and_repairs_corrupt_entries() {
        let root = std::env::temp_dir().join(format!("feedlizard-images-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let cache = DiskCache::new(root.clone());
        let old = root.join("old.image");
        fs::File::create(&old)
            .unwrap()
            .set_len(MAX_DISK_CACHE_BYTES)
            .unwrap();
        let path = root.join("current.image");
        let request = Request {
            url: "https://example.com/a.png".into(),
            width: 64,
            height: 64,
            fit: Fit::Contain,
        };
        fs::write(&path, b"partial").unwrap();
        assert!(read_cached(&cache, &path, &request).is_none());
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(8, 4)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        cache.save(&path, bytes.get_ref()).unwrap();
        assert!(!old.exists());
        assert!(*cache.remaining.lock().unwrap() > 0);
        let hit = read_cached(&cache, &path, &request).unwrap();
        assert_eq!((hit.width, hit.height), (8, 4));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prepared_covers_follow_source_and_size_and_recover_from_corruption() {
        let root = std::env::temp_dir().join(format!("feedlizard-previews-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let cache = DiskCache::new(root.clone());
        let png = |red| {
            let source = image::RgbaImage::from_pixel(32, 16, image::Rgba([red, 0, 0, 255]));
            let mut data = Cursor::new(Vec::new());
            DynamicImage::ImageRgba8(source)
                .write_to(&mut data, ImageFormat::Png)
                .unwrap();
            data.into_inner()
        };
        let source = png(42);
        let mut req = Request {
            url: "https://example.com/topic.png".into(),
            width: 16,
            height: 12,
            fit: Fit::Cover,
        };
        let first = cache.prepare(&source, &req).unwrap();
        let path = fs::read_dir(&root).unwrap().next().unwrap().unwrap().path();
        assert_eq!(read_preview(&path, &req).unwrap().rgba, first.rgba);
        assert_eq!(cache.prepare(&source, &req).unwrap().rgba, first.rgba);
        for data in [vec![0; first.rgba.len() + 32], vec![1; 10]] {
            fs::write(&path, data).unwrap();
            assert!(read_preview(&path, &req).is_none());
            assert_eq!(cache.prepare(&source, &req).unwrap().rgba, first.rgba);
            assert!(read_preview(&path, &req).is_some());
        }
        assert_eq!(cache.prepare(&png(98), &req).unwrap().rgba[0], 98);
        req.width = 12;
        req.height = 16;
        let resized = cache.prepare(&source, &req).unwrap();
        assert_eq!((resized.width, resized.height), (12, 16));
        req.fit = Fit::Contain;
        assert_eq!(cache.prepare(&source, &req).unwrap().height, 6);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cache_reclaims_previews_before_offline_originals() {
        let root = std::env::temp_dir().join(format!("feedlizard-trim-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let cache = DiskCache::new(root.clone());
        let original = root.join("original.image");
        let preview = root.join("preview-v1-example.image");
        fs::File::create(&original)
            .unwrap()
            .set_len(MAX_DISK_CACHE_BYTES / 2)
            .unwrap();
        fs::File::create(&preview)
            .unwrap()
            .set_len(MAX_DISK_CACHE_BYTES / 2)
            .unwrap();
        cache.save(&root.join("new.image"), b"new").unwrap();
        assert!(original.exists());
        assert!(!preview.exists());

        // A derived crop alone must never displace an original, even in a
        // cache filled by an older version with no previews to reclaim.
        let cache = DiskCache::new(root.clone());
        fs::File::create(&original)
            .unwrap()
            .set_len(MAX_DISK_CACHE_BYTES - 3)
            .unwrap();
        assert!(cache.save(&preview, b"preview").is_err());
        assert!(original.exists());
        assert!(!preview.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn decodes_standard_favicon_ico() {
        let image = image::RgbaImage::from_pixel(32, 32, image::Rgba([93, 63, 211, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut bytes, ImageFormat::Ico)
            .unwrap();
        let decoded = decode(
            bytes.get_ref(),
            &Request {
                url: "https://example.com/favicon.ico".into(),
                width: 24,
                height: 24,
                fit: Fit::Contain,
            },
        )
        .unwrap();
        assert_eq!((decoded.width, decoded.height), (24, 24));
    }
}

pub mod turn;
