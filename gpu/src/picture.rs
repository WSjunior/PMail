//! Pictures in the text: a `data:` URL decoded to the RGBA pixels vello draws.

use base64::Engine as _;
use png::{ColorType, Transformations};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

/// A decoded picture, unpremultiplied RGBA, 8 bits a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

/// The picture a `data:image/png` or `data:image/jpeg` base64 URL holds, or none for anything else.
pub(crate) fn decode(url: &str) -> Option<Picture> {
    let (kind, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?;
    match kind {
        "image/png" => png(&bytes),
        "image/jpeg" | "image/jpg" => jpeg(&bytes),
        _ => None,
    }
}

fn png(bytes: &[u8]) -> Option<Picture> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    // Palettes and low bit depths expand to 8-bit channels, with alpha from a tRNS chunk.
    decoder.set_transformations(Transformations::normalize_to_color8() | Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buffer).ok()?;
    buffer.truncate(frame.buffer_size());
    let rgba = match frame.color_type {
        ColorType::Rgba => buffer,
        ColorType::Rgb => buffer
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        ColorType::GrayscaleAlpha => buffer
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[g, a]| [g, g, g, a])
            .collect(),
        ColorType::Grayscale => buffer.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        ColorType::Indexed => return None,
    };
    Some(Picture {
        width: frame.width,
        height: frame.height,
        rgba,
    })
}

fn jpeg(bytes: &[u8]) -> Option<Picture> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let rgba = decoder.decode().ok()?;
    let (width, height) = decoder.dimensions()?;
    Some(Picture {
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
        rgba,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Two pixels: red, then blue.
    pub(crate) const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADklEQVR4nGP4z8AAQv8BD/kD/YURmXYAAAAASUVORK5CYII=";
    /// Four by eighty, green.
    pub(crate) const TALL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAABQCAYAAAA+7tSfAAAAH0lEQVR4nGNgaGD4j4JHBUbDYzQ5jOaG0cLgPxllIQBvmt7QrJrk/QAAAABJRU5ErkJggg==";
    /// Three by two, green.
    const JPEG: &str = "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgICAgMCAgIDAwMDBAYEBAQEBAgGBgUGCQgKCgkICQkKDA8MCgsOCwkJDRENDg8QEBEQCgwSExIQEw8QEBD/2wBDAQMDAwQDBAgEBAgQCwkLEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBD/wAARCAACAAMDAREAAhEBAxEB/8QAFAABAAAAAAAAAAAAAAAAAAAABv/EABQQAQAAAAAAAAAAAAAAAAAAAAD/xAAVAQEBAAAAAAAAAAAAAAAAAAAICf/EABQRAQAAAAAAAAAAAAAAAAAAAAD/2gAMAwEAAhEDEQA/AHYPpxP/2Q==";

    #[test]
    fn a_png_decodes_to_its_pixels() {
        let picture = decode(PNG).map(|p| (p.width, p.height, p.rgba));
        assert_eq!(picture, Some((2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255])));
    }

    #[test]
    fn a_jpeg_decodes_to_its_size_in_rgba() {
        let picture = decode(JPEG).map(|p| (p.width, p.height, p.rgba.len()));
        assert_eq!(picture, Some((3, 2, 3 * 2 * 4)));
    }

    #[test]
    fn a_jpeg_keeps_its_color() {
        let green = decode(JPEG)
            .and_then(|p| p.rgba.get(..4).map(<[u8]>::to_vec))
            .unwrap_or_default();
        assert!(
            green[1] > 200 && green[0] < 40 && green[2] < 40 && green[3] == 255,
            "{green:?}"
        );
    }

    #[test]
    fn something_else_is_no_picture() {
        assert_eq!(decode("data:text/plain;base64,aGk="), None);
    }
}
