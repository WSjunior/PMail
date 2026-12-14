//! The tray icon's pixels: the PMail icon decoded once, and the copy with a red dot for unread mail.

use image::{ImageFormat, RgbaImage};

use super::Error;

/// The icon the tray and the notifications show.
pub const ICON_PNG: &[u8] = include_bytes!("../../../../assets/icon/icon-256.png");

/// The dot's colour (a clear red) and the ring that sets it off from the icon.
const RED: [u8; 3] = [0xE5, 0x2B, 0x2B];
const RING: [u8; 3] = [0xFF, 0xFF, 0xFF];

/// The dot's radius and its ring's width, as fractions of the icon's width.
const RADIUS: f32 = 0.19;
const RING_WIDTH: f32 = 0.045;

/// The icon decoded to 8-bit RGBA.
///
/// # Errors
/// [`Error::Icon`] when the embedded bytes are no PNG.
pub fn icon() -> Result<RgbaImage, Error> {
    Ok(image::load_from_memory_with_format(ICON_PNG, ImageFormat::Png)
        .map_err(|e| Error::Icon(e.to_string()))?
        .into_rgba8())
}

/// A copy of `image` with the unread dot in the top right corner.
#[must_use]
pub fn with_badge(image: &RgbaImage) -> RgbaImage {
    let mut out = image.clone();
    let (width, height) = image.dimensions();
    #[expect(clippy::cast_precision_loss, reason = "an icon's side is far below 2^24")]
    let side = width.min(height) as f32;
    let radius = side * RADIUS;
    let outer = radius + side * RING_WIDTH;
    #[expect(clippy::cast_precision_loss, reason = "an icon's side is far below 2^24")]
    let (cx, cy) = (width as f32 - outer, outer);
    for (x, y, pixel) in out.enumerate_pixels_mut() {
        #[expect(clippy::cast_precision_loss, reason = "an icon's side is far below 2^24")]
        let distance = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
        // How much of the pixel each disc covers: a one-pixel ramp across the edge.
        let ring = (outer + 0.5 - distance).clamp(0.0, 1.0);
        if ring == 0.0 {
            continue;
        }
        let dot = (radius + 0.5 - distance).clamp(0.0, 1.0);
        blend(&mut pixel.0, RING, ring);
        blend(&mut pixel.0, RED, dot);
    }
    out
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

    fn blank(size: u32) -> RgbaImage {
        RgbaImage::new(size, size)
    }

    fn pixel(image: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
        image.get_pixel(x, y).0
    }

    #[test]
    fn the_embedded_icon_decodes_to_rgba() {
        assert_eq!(icon().unwrap().dimensions(), (256, 256));
    }

    #[test]
    fn the_badge_puts_an_opaque_red_dot_in_the_top_right_corner() {
        let badged = with_badge(&blank(100));
        // The dot's centre sits one radius plus the ring in from the top and right edges.
        assert_eq!(pixel(&badged, 76, 23), [0xE5, 0x2B, 0x2B, 0xFF]);
    }

    #[test]
    fn the_dot_has_a_white_ring() {
        let badged = with_badge(&blank(100));
        // Just outside the red disc, inside the ring, on the dot's horizontal line.
        assert_eq!(pixel(&badged, 76 - 21, 23), [0xFF, 0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn the_badge_leaves_the_rest_of_the_icon_alone() {
        let icon = RgbaImage::from_pixel(100, 100, image::Rgba([0x40; 4]));
        let badged = with_badge(&icon);
        for (x, y) in [(0, 0), (0, 99), (99, 99), (30, 60), (50, 23), (76, 52)] {
            assert_eq!(pixel(&badged, x, y), [0x40; 4], "({x}, {y})");
        }
    }

    #[test]
    fn the_dot_edge_is_blended_not_jagged() {
        let badged = with_badge(&blank(100));
        assert!(badged.pixels().any(|p| p.0[3] > 0 && p.0[3] < 0xFF));
    }
}
