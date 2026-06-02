//! The text layer: renders every [`TextBox`] on a slide with glyphon.
//!
//! Each box is laid out independently inside its own rectangle (position, size,
//! alignment, vertical alignment, font size, bold, shadow). All boxes are
//! uploaded in a single glyphon `prepare`/`render` for efficiency. Glyphs are
//! rasterized at the actual output pixel size so text stays crisp at projection
//! resolution; a drop shadow is a second offset dark copy drawn behind the main.

use anyhow::Result;
use glyphon::cosmic_text::Align;
use glyphon::{
    Attrs, Buffer, Cache, Color, Family, FontSystem, Metrics, Resolution, Shaping, SwashCache,
    TextArea, TextAtlas, TextBounds, TextRenderer, Viewport, Weight,
};
use lumen_core::{HAlign, TextBox, VAlign};

// Embedded so the binary is self-contained and cross-platform deterministic.
const FONT_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/AtkinsonHyperlegible-Regular.ttf");
const FONT_BOLD: &[u8] = include_bytes!("../../../assets/fonts/AtkinsonHyperlegible-Bold.ttf");
const FONT_FAMILY: &str = "Atkinson Hyperlegible";

pub struct TextLayer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    atlas: TextAtlas,
    viewport: Viewport,
    renderer: TextRenderer,
    has_content: bool,
}

impl TextLayer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> TextLayer {
        let mut font_system = FontSystem::new();
        font_system.db_mut().load_font_data(FONT_REGULAR.to_vec());
        font_system.db_mut().load_font_data(FONT_BOLD.to_vec());

        let swash_cache = SwashCache::new();
        let cache = Cache::new(device);
        let viewport = Viewport::new(device, &cache);
        let mut atlas = TextAtlas::new(device, queue, &cache, format);
        let renderer =
            TextRenderer::new(&mut atlas, device, wgpu::MultisampleState::default(), None);

        TextLayer {
            font_system,
            swash_cache,
            atlas,
            viewport,
            renderer,
            has_content: false,
        }
    }

    /// Lay out and upload all `boxes` for a `target`-sized frame. Call before
    /// [`TextLayer::record`] each frame.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: (u32, u32),
        boxes: &[TextBox],
    ) -> Result<()> {
        let (tw, th) = (target.0 as f32, target.1 as f32);
        let scale = th / 1080.0; // design px -> output px

        self.has_content = boxes.iter().any(|b| !b.text.trim().is_empty());
        if !self.has_content {
            return Ok(());
        }

        // Phase 1: build + shape a Buffer for each non-empty box (mutates the
        // font system), recording the placement we computed for each.
        struct Placed {
            buffer: Buffer,
            left: f32,
            top: f32,
            shadow_off: Option<([f32; 2], [f32; 4])>,
            color: [f32; 4],
            bounds: TextBounds,
        }
        let mut placed: Vec<Placed> = Vec::with_capacity(boxes.len());

        for b in boxes {
            if b.text.trim().is_empty() {
                continue;
            }
            let font_px = b.font_px * scale;
            let line_px = font_px * b.line_height;
            let pad = b.padding * scale;

            let bx = b.rect.x * tw;
            let by = b.rect.y * th;
            let bw = b.rect.w * tw;
            let bh = b.rect.h * th;
            let inner_w = (bw - 2.0 * pad).max(1.0);
            let inner_h = (bh - 2.0 * pad).max(1.0);

            let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(font_px, line_px));
            buffer.set_size(&mut self.font_system, Some(inner_w), Some(inner_h));
            let attrs = Attrs::new()
                .family(Family::Name(FONT_FAMILY))
                .weight(if b.bold { Weight::BOLD } else { Weight::NORMAL });
            buffer.set_text(&mut self.font_system, &b.text, &attrs, Shaping::Advanced);

            let align = match b.align {
                HAlign::Left => Align::Left,
                HAlign::Center => Align::Center,
                HAlign::Right => Align::Right,
            };
            for line in buffer.lines.iter_mut() {
                line.set_align(Some(align));
            }
            buffer.shape_until_scroll(&mut self.font_system, false);

            let text_h: f32 = buffer
                .layout_runs()
                .map(|r| r.line_top + r.line_height)
                .fold(0.0, f32::max);

            let left = bx + pad;
            let top = match b.valign {
                VAlign::Top => by + pad,
                VAlign::Center => by + pad + (inner_h - text_h) * 0.5,
                VAlign::Bottom => by + pad + (inner_h - text_h),
            }
            .max(by + pad);

            placed.push(Placed {
                buffer,
                left,
                top,
                shadow_off: b.shadow.map(|s| ([s.offset[0] * scale, s.offset[1] * scale], s.color)),
                color: b.color,
                bounds: TextBounds {
                    left: (bx + pad) as i32,
                    top: (by + pad) as i32,
                    right: (bx + bw - pad) as i32,
                    bottom: (by + bh - pad) as i32,
                },
            });
        }

        // Phase 2: build the TextAreas (shadow drawn before main) referencing the
        // buffers, then upload them all at once.
        let mut areas: Vec<TextArea> = Vec::with_capacity(placed.len() * 2);
        for p in &placed {
            if let Some((off, color)) = p.shadow_off {
                areas.push(TextArea {
                    buffer: &p.buffer,
                    left: p.left + off[0],
                    top: p.top + off[1],
                    scale: 1.0,
                    bounds: p.bounds,
                    default_color: to_color(color),
                    custom_glyphs: &[],
                });
            }
            areas.push(TextArea {
                buffer: &p.buffer,
                left: p.left,
                top: p.top,
                scale: 1.0,
                bounds: p.bounds,
                default_color: to_color(p.color),
                custom_glyphs: &[],
            });
        }

        self.viewport
            .update(queue, Resolution { width: target.0, height: target.1 });
        self.renderer.prepare(
            device,
            queue,
            &mut self.font_system,
            &mut self.atlas,
            &self.viewport,
            areas,
            &mut self.swash_cache,
        )?;
        Ok(())
    }

    /// Record the prepared text into a render pass that has *loaded* (preserved)
    /// the background + fills.
    pub fn record<'pass>(&'pass self, pass: &mut wgpu::RenderPass<'pass>) {
        if !self.has_content {
            return;
        }
        if let Err(e) = self.renderer.render(&self.atlas, &self.viewport, pass) {
            log::warn!("text render failed: {e:?}");
        }
    }

    pub fn has_content(&self) -> bool {
        self.has_content
    }
}

fn to_color(c: [f32; 4]) -> Color {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::rgba(q(c[0]), q(c[1]), q(c[2]), q(c[3]))
}
