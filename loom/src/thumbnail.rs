//! Thumbnails of attached images: small copies for the cards' tiles, so a
//! page doesn't load every photo in full.
//!
//! JPEG, PNG and WebP images are read; others (GIF, whose animation a
//! thumbnail would freeze, and AVIF, which needs a C library to decode)
//! aren't, and the tiles show the original instead.

use std::io::Cursor;

use image::{
    DynamicImage, ImageDecoder, ImageEncoder, ImageReader,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
};

/// The types of the images that get thumbnails.
pub const TYPES: [&str; 3] = ["image/jpeg", "image/png", "image/webp"];

/// The length of a thumbnail's shortest side, in pixels. The tiles are about
/// 86 CSS pixels wide (see `.entry-images` in `loom.css`), so this stays sharp
/// on screens with three pixels per CSS pixel; the tiles crop the rest.
const SHORTEST_SIDE: u32 = 256;

/// The quality of JPEG thumbnails, from 1 to 100.
const JPEG_QUALITY: u8 = 80;

/// A thumbnail's encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// For most images.
    Jpeg,

    /// For images with transparent parts, which JPEG can't keep.
    Png,
}

impl Kind {
    /// The extension for its files, which also tells their type.
    pub fn extension(self) -> &'static str {
        match self {
            Kind::Jpeg => "jpg",
            Kind::Png => "png",
        }
    }

    /// The type to serve its files with.
    pub fn content_type(self) -> &'static str {
        match self {
            Kind::Jpeg => "image/jpeg",
            Kind::Png => "image/png",
        }
    }
}

/// Makes a thumbnail of the image in `content`: turned upright (phone photos
/// often store their rotation apart, in their EXIF data), with its shortest
/// side scaled down to `SHORTEST_SIDE` (smaller images keep their size), and
/// with the image's color profile, so its colors stay the same.
///
/// It decodes the whole image, so it takes a while for big photos: call it
/// away from the tasks serving requests.
pub fn make(content: &[u8]) -> image::ImageResult<(Vec<u8>, Kind)> {
    let mut decoder = ImageReader::new(Cursor::new(content))
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let icc_profile = decoder.icc_profile()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);

    let (width, height) = (image.width(), image.height());
    let shortest = width.min(height);
    if shortest > SHORTEST_SIDE {
        // Scaled in u64, so big sides can't overflow; the result is at most
        // the original side, so it fits back in a u32.
        let scale = |side: u32| {
            let scaled = u64::from(side) * u64::from(SHORTEST_SIDE) / u64::from(shortest);
            u32::try_from(scaled).unwrap_or(side).max(1)
        };
        image = image.thumbnail_exact(scale(width), scale(height));
    }

    let mut thumbnail = Vec::new();
    if is_transparent(&image) {
        let image = image.to_rgba8();
        let mut encoder = PngEncoder::new(&mut thumbnail);
        if let Some(profile) = icc_profile {
            // Without the profile, the colors are a bit off, but the
            // thumbnail is still fine.
            let _ = encoder.set_icc_profile(profile);
        }
        encoder.write_image(
            &image,
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )?;
        Ok((thumbnail, Kind::Png))
    } else {
        let image = image.to_rgb8();
        let mut encoder = JpegEncoder::new_with_quality(&mut thumbnail, JPEG_QUALITY);
        if let Some(profile) = icc_profile {
            let _ = encoder.set_icc_profile(profile);
        }
        encoder.write_image(
            &image,
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgb8,
        )?;
        Ok((thumbnail, Kind::Jpeg))
    }
}

/// Whether any of the image's pixels is (even partly) transparent. Many
/// images have an alpha channel without using it; those can be JPEG.
fn is_transparent(image: &DynamicImage) -> bool {
    image.color().has_alpha() && image.to_rgba8().pixels().any(|pixel| pixel[3] < u8::MAX)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{
        DynamicImage, ImageEncoder, ImageFormat, ImageReader, Rgb, RgbImage, Rgba, RgbaImage,
        codecs::jpeg::JpegEncoder,
    };

    use super::{Kind, make};

    /// Encodes `image` in `format`.
    fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut bytes), format)
            .unwrap();
        bytes
    }

    /// Decodes a thumbnail, checking it's of `kind`.
    fn decode(bytes: &[u8], kind: Kind) -> DynamicImage {
        let reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .unwrap();
        let format = match kind {
            Kind::Jpeg => ImageFormat::Jpeg,
            Kind::Png => ImageFormat::Png,
        };
        assert_eq!(reader.format(), Some(format));
        reader.decode().unwrap()
    }

    #[test]
    fn scales_the_shortest_side() {
        let wide = DynamicImage::from(RgbImage::from_pixel(1000, 500, Rgb([200, 30, 30])));
        let (bytes, kind) = make(&encode(&wide, ImageFormat::Png)).unwrap();
        assert_eq!(kind, Kind::Jpeg);
        let thumbnail = decode(&bytes, kind);
        assert_eq!((thumbnail.width(), thumbnail.height()), (512, 256));

        let tall = DynamicImage::from(RgbImage::from_pixel(300, 900, Rgb([30, 30, 200])));
        let (bytes, kind) = make(&encode(&tall, ImageFormat::Jpeg)).unwrap();
        let thumbnail = decode(&bytes, kind);
        assert_eq!((thumbnail.width(), thumbnail.height()), (256, 768));

        let small = DynamicImage::from(RgbImage::from_pixel(100, 50, Rgb([30, 200, 30])));
        let (bytes, kind) = make(&encode(&small, ImageFormat::WebP)).unwrap();
        let thumbnail = decode(&bytes, kind);
        assert_eq!((thumbnail.width(), thumbnail.height()), (100, 50));
    }

    #[test]
    fn keeps_transparency() {
        let mut image = RgbaImage::from_pixel(600, 600, Rgba([0, 0, 0, 255]));
        image.put_pixel(0, 0, Rgba([0, 0, 0, 0]));
        let (bytes, kind) = make(&encode(&image.into(), ImageFormat::Png)).unwrap();
        assert_eq!(kind, Kind::Png);
        let thumbnail = decode(&bytes, kind);
        assert_eq!((thumbnail.width(), thumbnail.height()), (256, 256));
        assert!(thumbnail.color().has_alpha());

        // An alpha channel that's all opaque doesn't count.
        let opaque = RgbaImage::from_pixel(600, 600, Rgba([10, 20, 30, 255]));
        let (_, kind) = make(&encode(&opaque.into(), ImageFormat::Png)).unwrap();
        assert_eq!(kind, Kind::Jpeg);
    }

    #[test]
    fn turns_photos_upright() {
        // A landscape JPEG whose EXIF says to turn it 90 degrees clockwise
        // (orientation 6), as phones save portrait photos.
        let image = RgbImage::from_pixel(800, 400, Rgb([120, 120, 120]));
        let exif = [
            b"MM\x00\x2a\x00\x00\x00\x08".as_slice(), // big-endian TIFF, first IFD at 8
            &[0x00, 0x01],                            // one entry
            &[0x01, 0x12, 0x00, 0x03],                // orientation, a SHORT
            &[0x00, 0x00, 0x00, 0x01],                // one value
            &[0x00, 0x06, 0x00, 0x00],                // 6
            &[0x00, 0x00, 0x00, 0x00],                // no next IFD
        ]
        .concat();
        let mut photo = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut photo, 90);
        encoder.set_exif_metadata(exif).unwrap();
        encoder
            .write_image(&image, 800, 400, image::ExtendedColorType::Rgb8)
            .unwrap();

        let (bytes, kind) = make(&photo).unwrap();
        let thumbnail = decode(&bytes, kind);
        assert_eq!((thumbnail.width(), thumbnail.height()), (256, 512));
    }

    #[test]
    fn rejects_what_it_cant_read() {
        assert!(make(b"not an image").is_err());
        // GIF isn't read (see the module's documentation).
        let gif = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
        assert!(make(gif).is_err());
    }
}
