//! The tray icon's pixels: the PMail icon decoded once, and the copy with a red dot for unread mail.

use crate::error::Error;

/// The icon the tray and the notifications show.
pub const ICON_PNG: &[u8] = include_bytes!("../../../assets/icon/icon-256.png");

/// The dot's colour (a clear red) and the ring that sets it off from the icon.
const RED: [u8; 3] = [0xE5, 0x2B, 0x2B];
const RING: [u8; 3] = [0xFF, 0xFF, 0xFF];

/// The dot's radius and its ring's width, as fractions of the icon's width.
const RADIUS: f32 = 0.19;
const RING_WIDTH: f32 = 0.045;

/// An image as rows of RGBA bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Rgba {
    /// Decodes a PNG into 8-bit RGBA.
    ///
    /// # Errors
    /// [`Error::Icon`] when the bytes are no PNG this can expand to RGBA.
    pub fn decode(png_bytes: &[u8]) -> Result<Self, Error> {
        let fail = |e: png::DecodingError| Error::Icon(e.to_string());
        let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
        decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
        let mut reader = decoder.read_info().map_err(fail)?;
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| Error::Icon("the image is too large".into()))?;
        let mut buffer = vec![0; size];
        let frame = reader.next_frame(&mut buffer).map_err(fail)?;
        buffer.truncate(frame.buffer_size());
        let pixels = match frame.color_type {
            png::ColorType::Rgba => buffer,
            png::ColorType::GrayscaleAlpha => buffer
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|&[grey, alpha]| [grey, grey, grey, alpha])
                .collect(),
            other => return Err(Error::Icon(format!("unexpected colour type {other:?}"))),
        };
        let image = Self {
            width: frame.width,
            height: frame.height,
            pixels,
        };
        image.check()?;
        Ok(image)
    }

    /// A copy with the unread dot in the top right corner.
    ///
    /// # Errors
    /// [`Error::Icon`] when the pixels do not fill `width` by `height`.
    pub fn with_badge(&self) -> Result<Self, Error> {
        self.check()?;
        let mut out = self.clone();
        #[expect(clippy::cast_precision_loss, reason = "an icon's side is far below 2^24")]
        let side = self.width.min(self.height) as f32;
        let radius = side * RADIUS;
        let outer = radius + side * RING_WIDTH;
        #[expect(clippy::cast_precision_loss, reason = "an icon's side is far below 2^24")]
        let (cx, cy) = (self.width as f32 - outer, outer);
        for y in 0..self.height {
            for x in 0..self.width {
                #[expect(clippy::cast_precision_loss, reason = "an icon's side is far below 2^24")]
                let distance = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                // How much of the pixel each disc covers: a one-pixel ramp across the edge.
                let ring = (outer + 0.5 - distance).clamp(0.0, 1.0);
                if ring == 0.0 {
                    continue;
                }
                let dot = (radius + 0.5 - distance).clamp(0.0, 1.0);
                let at = ((y * self.width + x) * 4) as usize;
                let pixel = &mut out.pixels[at..at + 4];
                blend(pixel, RING, ring);
                blend(pixel, RED, dot);
            }
        }
        Ok(out)
    }

    /// Refuses pixels that do not fill the size.
    fn check(&self) -> Result<(), Error> {
        let expected = u64::from(self.width) * u64::from(self.height) * 4;
        if self.pixels.len() as u64 == expected {
            Ok(())
        } else {
            Err(Error::Icon(format!(
                "{} bytes for {}x{} pixels",
                self.pixels.len(),
                self.width,
                self.height
            )))
        }
    }
}

/// Paints an opaque `colour` over `pixel` (straight RGBA) with coverage `cover`.
fn blend(pixel: &mut [u8], colour: [u8; 3], cover: f32) {
    if cover <= 0.0 {
        return;
    }
    let below = f32::from(pixel[3]) / 255.0;
    let alpha = cover + below * (1.0 - cover);
    for (channel, &top) in pixel.iter_mut().zip(&colour) {
        let mixed = (f32::from(top) * cover + f32::from(*channel) * below * (1.0 - cover)) / alpha;
        *channel = to_byte(mixed);
    }
    pixel[3] = to_byte(alpha * 255.0);
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a byte's range first"
)]
fn to_byte(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Rgba {
        fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
            let at = ((y * self.width + x) * 4) as usize;
            [
                self.pixels[at],
                self.pixels[at + 1],
                self.pixels[at + 2],
                self.pixels[at + 3],
            ]
        }
    }

    fn blank(size: u32) -> Rgba {
        Rgba {
            width: size,
            height: size,
            pixels: vec![0; (size * size * 4) as usize],
        }
    }

    #[test]
    fn the_embedded_icon_decodes_to_rgba() {
        let icon = Rgba::decode(ICON_PNG).unwrap();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.pixels.len(), 256 * 256 * 4);
    }

    #[test]
    fn the_badge_puts_an_opaque_red_dot_in_the_top_right_corner() {
        let badged = blank(100).with_badge().unwrap();
        // The dot's centre sits one radius plus the ring in from the top and right edges.
        assert_eq!(badged.pixel(76, 23), [0xE5, 0x2B, 0x2B, 0xFF]);
    }

    #[test]
    fn the_dot_has_a_white_ring() {
        let badged = blank(100).with_badge().unwrap();
        // Just outside the red disc, inside the ring, on the dot's horizontal line.
        assert_eq!(badged.pixel(76 - 21, 23), [0xFF, 0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn the_badge_leaves_the_rest_of_the_icon_alone() {
        let mut icon = blank(100);
        icon.pixels.iter_mut().for_each(|b| *b = 0x40);
        let badged = icon.with_badge().unwrap();
        for (x, y) in [(0, 0), (0, 99), (99, 99), (30, 60), (50, 23), (76, 52)] {
            assert_eq!(badged.pixel(x, y), [0x40; 4], "({x}, {y})");
        }
    }

    #[test]
    fn the_dot_edge_is_blended_not_jagged() {
        let badged = blank(100).with_badge().unwrap();
        assert!(badged.pixels.chunks(4).any(|p| p[3] > 0 && p[3] < 0xFF));
    }

    #[test]
    fn pixels_that_do_not_fill_the_size_are_refused() {
        let wrong = Rgba {
            width: 10,
            height: 10,
            pixels: vec![0; 12],
        };
        assert!(matches!(wrong.with_badge(), Err(Error::Icon(_))));
    }
}
