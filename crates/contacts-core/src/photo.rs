//! Normalizing photos before they are stored in a card.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader};

use crate::model::Photo;

/// Largest side of a stored photo, in pixels.
pub const MAX_PHOTO_SIZE: u32 = 512;

/// JPEG quality of stored photos.
const JPEG_QUALITY: u8 = 85;

/// Errors from [`normalize_photo`].
#[derive(Debug, thiserror::Error)]
pub enum PhotoError {
    /// Not a JPEG or PNG image, or a broken one.
    #[error("unsupported or broken image: {0}")]
    Decode(String),
    /// Encoding the JPEG failed.
    #[error("could not encode photo: {0}")]
    Encode(String),
}

/// Turns any JPEG or PNG into a contact photo: center-cropped to a square, scaled
/// down to at most 512×512 pixels, encoded as JPEG with quality 85.
pub fn normalize_photo(bytes: &[u8]) -> Result<Photo, PhotoError> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| PhotoError::Decode(e.to_string()))?;
    if !matches!(reader.format(), Some(ImageFormat::Jpeg | ImageFormat::Png)) {
        return Err(PhotoError::Decode("only JPEG and PNG are supported".into()));
    }
    let image = reader
        .decode()
        .map_err(|e| PhotoError::Decode(e.to_string()))?;

    let side = image.width().min(image.height());
    let x = (image.width() - side) / 2;
    let y = (image.height() - side) / 2;
    let mut square = image.crop_imm(x, y, side, side);
    if side > MAX_PHOTO_SIZE {
        square = square.resize_exact(MAX_PHOTO_SIZE, MAX_PHOTO_SIZE, FilterType::Lanczos3);
    }
    // JPEG has no alpha channel.
    let rgb = DynamicImage::ImageRgb8(square.to_rgb8());

    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode_image(&rgb)
        .map_err(|e| PhotoError::Encode(e.to_string()))?;
    Ok(Photo {
        bytes: out,
        mime: "image/jpeg".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut img = RgbaImage::new(width, height);
        for (x, _, px) in img.enumerate_pixels_mut() {
            // Left third red, rest blue: the crop must keep the center.
            *px = if x < width / 3 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 255, 128])
            };
        }
        let mut out = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .expect("encode png");
        out
    }

    fn decode(photo: &Photo) -> DynamicImage {
        image::load_from_memory_with_format(&photo.bytes, ImageFormat::Jpeg).expect("jpeg")
    }

    #[test]
    fn crops_and_scales() {
        let photo = normalize_photo(&png(1200, 800)).expect("normalize");
        assert_eq!(photo.mime, "image/jpeg");
        let img = decode(&photo);
        assert_eq!((img.width(), img.height()), (512, 512));
        // The 800 px wide center crop starts at x=200; the red third ends at x=400,
        // so the left quarter of the result is red, the right side blue.
        let rgb = img.to_rgb8();
        assert!(rgb.get_pixel(20, 256)[0] > 200);
        assert!(rgb.get_pixel(500, 256)[2] > 100 && rgb.get_pixel(500, 256)[0] < 60);
    }

    #[test]
    fn small_images_are_not_enlarged() {
        let img = decode(&normalize_photo(&png(40, 100)).expect("normalize"));
        assert_eq!((img.width(), img.height()), (40, 40));
        let again =
            decode(&normalize_photo(&normalize_photo(&png(40, 100)).expect("a").bytes).expect("b"));
        assert_eq!((again.width(), again.height()), (40, 40));
    }

    #[test]
    fn rejects_other_data() {
        assert!(normalize_photo(b"not an image").is_err());
        assert!(normalize_photo(b"GIF89a....").is_err());
        assert!(normalize_photo(&[]).is_err());
    }
}
