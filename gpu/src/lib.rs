//! PMail's GPU module: the compose editor, drawn on a canvas.
//!
//! Exact's text fields edit plain text only, so the message body is a canvas: parley lays the document
//! (`pmail-editor`) out, which tells where every character is; vello draws it; the canvas's pointer events place
//! the caret and select; and typing reaches the surface from a hidden text field the app keeps focused, through
//! `postMessage` (the protocol is in [`protocol`]). The surface publishes the HTML and the caret's style back.

mod clipboard;
mod editing;
mod layout;
mod paint;
mod picture;
mod protocol;

use exact_gpu::{Frame, InputEvent, PointerPhase, Registry, Surface, SurfaceError, Value, wgpu};
use vello::peniko::Color;

use editing::Editor;

static RUBIK: &[u8] = include_bytes!("../../assets/fonts/Rubik.ttf");

/// The compose canvas.
struct Compose {
    editor: Editor,
    /// Presses so far: the app takes focus back to its hidden field when this grows.
    presses: u32,
    published: String,
    /// The draft the editor holds, by the number the app gave it.
    draft: Option<f64>,
    renderer: Option<vello::Renderer>,
    /// vello renders into a storage texture of its own, copied onto the canvas's target.
    target: Option<(wgpu::Texture, wgpu::TextureView)>,
    blitter: Option<(wgpu::TextureFormat, wgpu::util::TextureBlitter)>,
}

impl Compose {
    fn new() -> Self {
        Self {
            editor: Editor::new(RUBIK),
            presses: 0,
            published: String::new(),
            draft: None,
            renderer: None,
            target: None,
            blitter: None,
        }
    }
}

impl Surface for Compose {
    /// `compose(seed, draft)`: the text a draft starts with and the draft's number. A new number starts the
    /// editor over with the seed; the same number keeps what was typed.
    fn bind(&mut self, inputs: &[Value], _: Option<f64>) -> Result<(), SurfaceError> {
        let seed = inputs.first().and_then(Value::as_str).unwrap_or_default();
        let draft = inputs.get(1).and_then(Value::as_number);
        if draft != self.draft {
            self.draft = draft;
            self.editor.load(seed);
        }
        Ok(())
    }

    fn size(&mut self, width: f32, height: f32) -> bool {
        self.editor.resize(width, height)
    }

    fn wants_input(&self) -> bool {
        true
    }

    fn input(&mut self, event: &InputEvent) {
        match event {
            InputEvent::Pointer {
                phase: PointerPhase::Down,
                x,
                y,
                shift_key,
                at_ms,
                ..
            } => {
                self.editor.press(*x, *y, *shift_key, *at_ms);
                self.presses = self.presses.wrapping_add(1);
            }
            InputEvent::Pointer {
                phase: PointerPhase::Move,
                x,
                y,
                buttons,
                ..
            } if buttons & 1 == 1 => {
                self.editor.drag(*x, *y);
            }
            InputEvent::Wheel { dy, .. } => self.editor.wheel(*dy),
            InputEvent::Message { text, .. } => {
                if let Some(command) = protocol::parse(text) {
                    self.editor.command(command);
                }
            }
            _ => {}
        }
    }

    fn published(&mut self) -> Option<String> {
        let state = self.editor.state(self.presses);
        if state == self.published {
            return None;
        }
        self.published.clone_from(&state);
        Some(state)
    }

    fn render(
        &mut self,
        frame: &Frame,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) -> bool {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a canvas is a few thousand pixels"
        )]
        let pixels = |points: f32| (points * frame.scale).round().max(1.0) as u32;
        let (width, height) = (pixels(frame.width), pixels(frame.height));
        let fits = self
            .target
            .as_ref()
            .is_some_and(|(texture, _)| texture.width() == width && texture.height() == height);
        if !fits {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("compose"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.target = Some((texture, texture_view));
        }
        if self.renderer.is_none() {
            self.renderer = vello::Renderer::new(device, vello::RendererOptions::default()).ok();
        }
        if self.blitter.as_ref().is_none_or(|(blitted, _)| *blitted != format) {
            self.blitter = Some((format, wgpu::util::TextureBlitter::new(device, format)));
        }
        let scene = paint::scene(&self.editor, f64::from(frame.scale), true);
        if let (Some(renderer), Some((_, texture_view)), Some((_, blitter))) =
            (&mut self.renderer, &self.target, &self.blitter)
        {
            let params = vello::RenderParams {
                base_color: Color::from_rgb8(255, 255, 255),
                width,
                height,
                antialiasing_method: vello::AaConfig::Area,
            };
            // vello 0.12 records and submits its own commands; only the copy onto the target goes into the
            // module's encoder. Its submit lands before the encoder's, so the copy reads the finished picture.
            if renderer
                .render_to_texture(device, queue, &scene, texture_view, &params)
                .is_ok()
            {
                blitter.copy(device, encoder, texture_view, view);
            }
        }
        false
    }

    fn frame_ready(&self) -> bool {
        true
    }
}

/// The module's surfaces: `exactSurface("compose")` in the app.
pub static REGISTRY: Registry = Registry {
    surfaces: &[("compose", 2, || Box::new(Compose::new()))],
    shaders: &[],
};
exact_gpu::module!(REGISTRY);
