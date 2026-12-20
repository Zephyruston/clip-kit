//! Validated clipboard content model.

use std::fmt;
use std::io::Cursor;

use image::{DynamicImage, ImageFormat, ImageReader};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// Maximum accepted text size in bytes.
pub const MAX_TEXT_BYTES: usize = 1_000_000;
/// Maximum accepted image size in bytes.
pub const MAX_IMAGE_BYTES: usize = 30_000_000;
/// Maximum accepted image pixel count (prevents decompression bombs).
pub const MAX_IMAGE_PIXELS: u64 = 100_000_000;

/// Supported image MIME types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageMime {
    Png,
    Jpeg,
}

impl ImageMime {
    pub fn from_mime(mime: &str) -> Option<Self> {
        match mime {
            "image/png" => Some(Self::Png),
            "image/jpeg" => Some(Self::Jpeg),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }

    fn format(self) -> ImageFormat {
        match self {
            Self::Png => ImageFormat::Png,
            Self::Jpeg => ImageFormat::Jpeg,
        }
    }
}

/// Kind of a history entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContentKind {
    Text,
    Image,
}

impl ContentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
        }
    }
}

/// Validated clipboard content. `Debug` is redacted and never prints the payload.
#[derive(Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Image { mime: ImageMime, bytes: Vec<u8> },
}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => write!(f, "Text(len={})", text.trim().chars().count()),
            Self::Image { mime, bytes } => {
                write!(f, "Image(mime={}, bytes={})", mime.as_str(), bytes.len())
            }
        }
    }
}

/// Content validation errors. Messages never include clipboard payloads.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ContentError {
    #[error("empty text")]
    EmptyText,
    #[error("text too large: {size} bytes")]
    TextTooLarge { size: usize },
    #[error("empty image")]
    EmptyImage,
    #[error("image too large: {size} bytes")]
    ImageTooLarge { size: usize },
    #[error("unsupported mime type: {0}")]
    UnsupportedMime(String),
    #[error("invalid UTF-8 text")]
    InvalidUtf8,
    #[error("invalid image: {0}")]
    InvalidImage(String),
    #[error("image too large: {width}x{height} pixels")]
    ImageTooLargePixels { width: u32, height: u32 },
}

impl Content {
    /// Validate and construct a trimmed, non-empty text content.
    pub fn text(raw: &str) -> Result<Self, ContentError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(ContentError::EmptyText);
        }
        if trimmed.len() > MAX_TEXT_BYTES {
            return Err(ContentError::TextTooLarge {
                size: trimmed.len(),
            });
        }
        Ok(Self::Text(trimmed.to_owned()))
    }

    /// Validate and construct an image content (MIME, size, header dimensions, pixel limit).
    ///
    /// Full decoding happens once in the storage/worker boundary (`Store::insert`), which
    /// rejects undecodable bytes as `InsertOutcome::Suppressed`.
    pub fn image(mime: &str, bytes: Vec<u8>) -> Result<Self, ContentError> {
        let parsed = ImageMime::from_mime(mime)
            .ok_or_else(|| ContentError::UnsupportedMime(mime.to_owned()))?;
        if bytes.is_empty() {
            return Err(ContentError::EmptyImage);
        }
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(ContentError::ImageTooLarge { size: bytes.len() });
        }
        validate_image_header(parsed, &bytes)?;
        Ok(Self::Image {
            mime: parsed,
            bytes,
        })
    }

    /// Construct an image from already validated storage bytes without decoding again.
    pub(crate) fn image_trusted(mime: ImageMime, bytes: Vec<u8>) -> Self {
        Self::Image { mime, bytes }
    }

    /// Parse captured bytes according to a clipboard MIME type.
    pub fn from_mime_bytes(mime: &str, bytes: Vec<u8>) -> Result<Self, ContentError> {
        if text_mime_allowed(mime) {
            if bytes.len() > MAX_TEXT_BYTES {
                return Err(ContentError::TextTooLarge { size: bytes.len() });
            }
            let text = String::from_utf8(bytes).map_err(|_| ContentError::InvalidUtf8)?;
            Self::text(&text)
        } else if let Some(image_mime) = ImageMime::from_mime(mime) {
            Self::image(image_mime.as_str(), bytes)
        } else {
            Err(ContentError::UnsupportedMime(mime.to_owned()))
        }
    }

    pub fn kind(&self) -> ContentKind {
        match self {
            Self::Text(_) => ContentKind::Text,
            Self::Image { .. } => ContentKind::Image,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Text(text) => text.trim().as_bytes(),
            Self::Image { bytes, .. } => bytes,
        }
    }

    pub fn mime(&self) -> &'static str {
        match self {
            Self::Text(_) => "text/plain;charset=utf-8",
            Self::Image { mime, .. } => mime.as_str(),
        }
    }

    pub fn hash(&self) -> [u8; 32] {
        let digest = Sha256::digest(self.bytes());
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        out
    }
}

/// Whether a clipboard text MIME type is accepted.
pub fn text_mime_allowed(mime: &str) -> bool {
    matches!(mime, "text/plain;charset=utf-8" | "text/plain")
        || mime.eq_ignore_ascii_case("UTF8_STRING")
        || mime.eq_ignore_ascii_case("TEXT")
}

/// Whether a clipboard MIME type is accepted by clip-kit.
pub fn mime_allowed(mime: &str) -> bool {
    text_mime_allowed(mime) || ImageMime::from_mime(mime).is_some()
}

/// Header-only validation: format, dimensions and pixel limit.
pub(crate) fn validate_image_header(
    mime: ImageMime,
    bytes: &[u8],
) -> Result<(u32, u32), ContentError> {
    let format = mime.format();
    let dim_reader = ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = dim_reader
        .into_dimensions()
        .map_err(|error| ContentError::InvalidImage(error.to_string()))?;
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if width == 0 || height == 0 || pixels > MAX_IMAGE_PIXELS {
        return Err(ContentError::ImageTooLargePixels { width, height });
    }
    Ok((width, height))
}

/// Decode image bytes with format, dimension and pixel limits enforced.
pub(crate) fn decode_image_checked(
    mime: ImageMime,
    bytes: &[u8],
) -> Result<DynamicImage, ContentError> {
    let format = mime.format();
    let (width, height) = validate_image_header(mime, bytes)?;
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some(pixels.saturating_mul(4).saturating_add(64 * 1024 * 1024));
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|error| ContentError::InvalidImage(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([255, 0, 0, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .expect("encode test png");
        out
    }

    #[test]
    fn text_trims_and_rejects_empty_and_oversized() {
        assert_eq!(
            Content::text("  hello 中文 \n").unwrap(),
            Content::Text("hello 中文".to_owned())
        );
        assert_eq!(Content::text("   \n\t"), Err(ContentError::EmptyText));
        let huge = "a".repeat(MAX_TEXT_BYTES + 1);
        assert_eq!(
            Content::text(&huge),
            Err(ContentError::TextTooLarge {
                size: MAX_TEXT_BYTES + 1
            })
        );
    }

    #[test]
    fn from_mime_bytes_accepts_text_mimes_and_rejects_unknown() {
        for mime in [
            "text/plain;charset=utf-8",
            "text/plain",
            "UTF8_STRING",
            "TEXT",
        ] {
            let content = Content::from_mime_bytes(mime, " hi ".as_bytes().to_vec()).unwrap();
            assert_eq!(content, Content::Text("hi".to_owned()));
        }
        assert_eq!(
            Content::from_mime_bytes("text/html", b"<b>x</b>".to_vec()),
            Err(ContentError::UnsupportedMime("text/html".to_owned()))
        );
        assert_eq!(
            Content::from_mime_bytes("UTF8_STRING", vec![0xff, 0xfe]),
            Err(ContentError::InvalidUtf8)
        );
    }

    #[test]
    fn image_validation_accepts_png_and_rejects_bad_inputs() {
        let png = png_bytes(4, 3);
        let content = Content::image("image/png", png.clone()).unwrap();
        assert_eq!(content.kind(), ContentKind::Image);
        assert_eq!(content.mime(), "image/png");
        assert_eq!(content.bytes(), png.as_slice());

        assert_eq!(
            Content::image("image/png", Vec::new()),
            Err(ContentError::EmptyImage)
        );
        assert_eq!(
            Content::image("image/gif", png.clone()),
            Err(ContentError::UnsupportedMime("image/gif".to_owned()))
        );
        assert!(matches!(
            Content::image("image/png", vec![0u8; MAX_IMAGE_BYTES + 1]),
            Err(ContentError::ImageTooLarge { .. })
        ));
        assert!(matches!(
            Content::image("image/png", b"not a png".to_vec()),
            Err(ContentError::InvalidImage(_))
        ));
    }

    #[test]
    fn debug_is_redacted() {
        let text = Content::Text("SECRET_MARKER_CONTENT".to_owned());
        let rendered = format!("{text:?}");
        assert!(!rendered.contains("SECRET_MARKER_CONTENT"));
        assert_eq!(rendered, "Text(len=21)");

        let png = png_bytes(2, 2);
        let image = Content::image("image/png", png).unwrap();
        let rendered = format!("{image:?}");
        assert!(rendered.starts_with("Image(mime=image/png, bytes="));
    }

    #[test]
    fn hash_is_stable_sha256_of_bytes() {
        let a = Content::Text("hello".to_owned());
        let b = Content::Text("hello".to_owned());
        let c = Content::Text("hello!".to_owned());
        assert_eq!(a.hash(), b.hash());
        assert_ne!(a.hash(), c.hash());
        // First three bytes of SHA-256("hello") are 2c f2 4d.
        assert_eq!(&a.hash()[..3], &[0x2c, 0xf2, 0x4d]);
    }
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    fn png_with_declared_size(width: u32, height: u32) -> Vec<u8> {
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(ihdr.len() as u32).to_be_bytes());
        chunk.extend_from_slice(b"IHDR");
        chunk.extend_from_slice(&ihdr);
        chunk.extend_from_slice(&crc32(&chunk[4..]).to_be_bytes());
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        out.extend_from_slice(&chunk);
        let idat_data = [0x78u8, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01];
        let mut idat = Vec::new();
        idat.extend_from_slice(&(idat_data.len() as u32).to_be_bytes());
        idat.extend_from_slice(b"IDAT");
        idat.extend_from_slice(&idat_data);
        idat.extend_from_slice(&crc32(&idat[4..]).to_be_bytes());
        out.extend_from_slice(&idat);
        out.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82]);
        out
    }

    #[test]
    fn image_pixel_limit_is_enforced_from_header_without_decoding() {
        let bomb = png_with_declared_size(20_000, 20_000);
        assert!(bomb.len() < 100);
        assert_eq!(
            Content::image("image/png", bomb),
            Err(ContentError::ImageTooLargePixels {
                width: 20_000,
                height: 20_000
            })
        );
        let zero = png_with_declared_size(0, 10);
        assert!(matches!(
            Content::image("image/png", zero),
            Err(ContentError::InvalidImage(_))
        ));
    }

    #[test]
    fn jpeg_and_exact_text_boundaries() {
        let rgb = image::RgbImage::from_pixel(4, 4, image::Rgb([10, 20, 30]));
        let mut jpeg = Vec::new();
        image::DynamicImage::ImageRgb8(rgb)
            .write_to(&mut Cursor::new(&mut jpeg), ImageFormat::Jpeg)
            .expect("encode jpeg");
        let content = Content::image("image/jpeg", jpeg).unwrap();
        assert_eq!(content.mime(), "image/jpeg");

        let exact = "a".repeat(MAX_TEXT_BYTES);
        assert!(Content::text(&exact).is_ok());
        let over = "a".repeat(MAX_TEXT_BYTES + 1);
        assert!(matches!(
            Content::text(&over),
            Err(ContentError::TextTooLarge { .. })
        ));
        // Oversized text is rejected by size before UTF-8 validation.
        let mut bad = vec![0xffu8; MAX_TEXT_BYTES + 1];
        bad[0] = b'a';
        assert!(matches!(
            Content::from_mime_bytes("text/plain;charset=utf-8", bad),
            Err(ContentError::TextTooLarge { .. })
        ));
    }

    #[test]
    fn text_bytes_are_normalized_for_hashing() {
        let raw = Content::Text("  trimmed  ".to_owned());
        let canonical = Content::text("trimmed").unwrap();
        assert_eq!(raw.bytes(), b"trimmed");
        assert_eq!(raw.hash(), canonical.hash());
    }
}
