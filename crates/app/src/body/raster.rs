//! The parts of a body the window cannot draw itself, painted on the CPU into a picture: gradients, shadows,
//! filtered layers, dashed lines, and shapes and pictures inside rounded clips.

use anyrender::recording::{RenderCommand, Scene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use kurbo::Affine;

use super::{Picture, Rect};

/// The most device pixels one painted part may take; a larger one is painted coarser and stretched, which suits
/// the smooth parts (gradients, shadows) that get that large.
const MOST: f64 = 4_000_000.;

/// Paints `commands` (the layers open around them included) over `area`, in logical pixels, at `scale` device
/// pixels per logical one. Returns the picture and where it goes, its edges on device pixels; nothing when the
/// area is empty or nothing shows in it.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a part's size in pixels is small and positive"
)]
pub(super) fn paint(commands: Vec<RenderCommand>, area: Rect, scale: f32) -> Option<(Picture, Rect)> {
    let scale = f64::from(scale.max(0.1));
    let (left, top) = ((f64::from(area.x) * scale).floor(), (f64::from(area.y) * scale).floor());
    let right = (f64::from(area.x + area.width) * scale).ceil();
    let bottom = (f64::from(area.y + area.height) * scale).ceil();
    let (wide, high) = (right - left, bottom - top);
    if wide < 1. || high < 1. {
        return None;
    }
    let coarse = (MOST / (wide * high)).sqrt().min(1.);
    let (width, height) = (
        (wide * coarse).ceil().max(1.) as u32,
        (high * coarse).ceil().max(1.) as u32,
    );
    let transform = Affine::scale_non_uniform(f64::from(width) / wide, f64::from(height) / high)
        * Affine::translate((-left, -top))
        * Affine::scale(scale);
    let scene = Scene {
        commands,
        ..Scene::new()
    };
    let rgba = anyrender::render_to_buffer::<VelloCpuImageRenderer, _>(
        |painter| scene.replay(painter, transform),
        width,
        height,
    );
    let (bgra, seen) = straight_bgra(rgba, true, true);
    if !seen {
        return None;
    }
    let place = Rect {
        x: (left / scale) as f32,
        y: (top / scale) as f32,
        width: (wide / scale) as f32,
        height: (high / scale) as f32,
    };
    Some((Picture { width, height, bgra }, place))
}

/// `pixels` (RGBA when `rgba`, else BGRA) as straight-alpha BGRA, the order and kind GPUI's pictures take, and
/// whether any of them shows.
pub(super) fn straight_bgra(mut pixels: Vec<u8>, rgba: bool, premultiplied: bool) -> (Vec<u8>, bool) {
    let mut seen = false;
    for pixel in pixels.as_chunks_mut::<4>().0 {
        seen |= pixel[3] > 0;
        if premultiplied {
            straighten(pixel);
        }
        if rgba {
            pixel.swap(0, 2);
        }
    }
    (pixels, seen)
}

/// Takes a premultiplied pixel's color out of its alpha.
fn straighten(pixel: &mut [u8; 4]) {
    let alpha = pixel[3];
    if alpha == 0 || alpha == 255 {
        return;
    }
    for channel in &mut pixel[..3] {
        let straight = (u32::from(*channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha);
        *channel = u8::try_from(straight).unwrap_or(u8::MAX);
    }
}
