//! Copied images: which formats are kept, and the thumbnail shown in the list.

use std::fmt;
use std::io::Cursor;
use std::sync::Arc;

use anyhow::{Context, Result};
use image::{DynamicImage, ImageFormat, ImageReader, Limits};

/// Image MIME types kept in history, in order of preference.
pub const IMAGE_MIMES: &[&str] = &["image/png", "image/jpeg"];

/// Thumbnails fit in this box (pixels); the list draws them at half the size,
/// so they stay sharp on a scaled display.
const THUMB_WIDTH: u32 = 192;
const THUMB_HEIGHT: u32 = 96;
/// Memory limit for decoding, so a small file cannot unpack into gigabytes.
const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;

/// The payload of an image entry. The bytes are kept exactly as copied.
#[derive(Clone, PartialEq, Eq)]
pub struct ImageData {
    pub mime: &'static str,
    pub bytes: Arc<[u8]>,
    /// PNG thumbnail.
    pub thumb: Arc<[u8]>,
}

// Messages carrying a clip may be logged; never print the pixels.
impl fmt::Debug for ImageData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageData")
            .field("mime", &self.mime)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// A decoded thumbnail, ready to draw.
#[derive(Debug, Clone)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// First supported image type the source offers, in our order of preference.
pub fn best_image_mime(mime_types: &[String]) -> Option<&'static str> {
    IMAGE_MIMES
        .iter()
        .copied()
        .find(|t| mime_types.iter().any(|m| m == t))
}

pub fn known_mime(mime: &str) -> Option<&'static str> {
    IMAGE_MIMES.iter().copied().find(|m| *m == mime)
}

fn decode(mime: &str, bytes: &[u8]) -> Result<DynamicImage> {
    let format = ImageFormat::from_mime_type(mime).context("unsupported image type")?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    reader.limits(limits);
    reader.decode().context("cannot decode image")
}

/// Checks that `bytes` really is an image; returns its label and payload.
pub fn read_image(mime: &'static str, bytes: Vec<u8>) -> Result<(String, ImageData)> {
    let img = decode(mime, &bytes)?;
    let kind = if mime == "image/png" { "PNG" } else { "JPEG" };
    let label = format!("Image {}×{} {kind}", img.width(), img.height());

    // `thumbnail` also enlarges, which only makes small icons blurry.
    let small = if img.width() > THUMB_WIDTH || img.height() > THUMB_HEIGHT {
        img.thumbnail(THUMB_WIDTH, THUMB_HEIGHT)
    } else {
        img
    };
    let mut thumb = Vec::new();
    DynamicImage::ImageRgba8(small.to_rgba8())
        .write_to(&mut Cursor::new(&mut thumb), ImageFormat::Png)
        .context("cannot encode thumbnail")?;

    Ok((label, ImageData { mime, bytes: bytes.into(), thumb: thumb.into() }))
}

pub fn decode_thumbnail(png: &[u8]) -> Option<Thumbnail> {
    let img = decode("image/png", png).ok()?.to_rgba8();
    Some(Thumbnail { width: img.width(), height: img.height(), rgba: img.into_raw() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(w: u32, h: u32, format: ImageFormat) -> Vec<u8> {
        let mut out = Vec::new();
        DynamicImage::new_rgb8(w, h).write_to(&mut Cursor::new(&mut out), format).unwrap();
        out
    }

    #[test]
    fn png_and_jpeg_get_a_label_and_thumbnail() {
        for (mime, format, name) in [
            ("image/png", ImageFormat::Png, "PNG"),
            ("image/jpeg", ImageFormat::Jpeg, "JPEG"),
        ] {
            let bytes = encoded(800, 600, format);
            let (label, data) = read_image(mime, bytes.clone()).unwrap();
            assert_eq!(label, format!("Image 800×600 {name}"));
            assert_eq!(&data.bytes[..], &bytes[..], "the original must not be re-encoded");
            let thumb = decode_thumbnail(&data.thumb).unwrap();
            assert_eq!((thumb.width, thumb.height), (128, 96));
            assert_eq!(thumb.rgba.len(), 128 * 96 * 4);
        }
    }

    #[test]
    fn small_images_are_not_enlarged() {
        let (_, data) = read_image("image/png", encoded(16, 16, ImageFormat::Png)).unwrap();
        let thumb = decode_thumbnail(&data.thumb).unwrap();
        assert_eq!((thumb.width, thumb.height), (16, 16));
    }

    #[test]
    fn broken_images_are_rejected() {
        assert!(read_image("image/png", b"not an image".to_vec()).is_err());
        let mut cut = encoded(800, 600, ImageFormat::Png);
        cut.truncate(cut.len() / 2);
        assert!(read_image("image/png", cut).is_err());
        assert!(decode_thumbnail(b"").is_none());
    }

    #[test]
    fn image_mime_preference() {
        let mimes = |m: &[&str]| m.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(best_image_mime(&mimes(&["image/jpeg", "image/png"])), Some("image/png"));
        assert_eq!(best_image_mime(&mimes(&["text/html", "image/jpeg"])), Some("image/jpeg"));
        assert_eq!(best_image_mime(&mimes(&["image/tiff"])), None);
    }

    #[test]
    fn debug_output_has_no_pixels() {
        let (_, data) = read_image("image/png", encoded(64, 64, ImageFormat::Png)).unwrap();
        assert!(format!("{data:?}").len() < 80);
    }
}
