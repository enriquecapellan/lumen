//! wgpu device/queue/surface ownership and the frame compositor.
//!
//! The compositor renders each slide (background + per-box fills + text) and,
//! during a crossfade, renders the *outgoing* and *incoming* slides into two
//! offscreen textures and blends them by an animated mix factor (`slide.rs` owns
//! the timing). "Cut" is just an instant swap of the live slide — no blend pass.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use lumen_core::{TextBox, TransitionKind};
use winit::window::Window;

use crate::background::{BackgroundSource, ImageBackground};
use crate::background_pass::BackgroundPass;
use crate::blend_pass::BlendPass;
use crate::box_fill_pass::BoxFillPass;
use crate::slide::{SlideContent, Timing, Transition};
use crate::text::TextLayer;

type Target = (wgpu::Texture, wgpu::TextureView);

pub struct Gpu {
    _window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,

    // Shared GPU pipelines (created once).
    background_pass: BackgroundPass,
    box_fill_pass: BoxFillPass,
    text: TextLayer,
    blend_pass: BlendPass,

    // Offscreen render targets for the crossfade (outgoing / incoming).
    target_a: Target,
    target_b: Target,

    // What we're showing, and any transition fading the previous slide out.
    live: SlideContent,
    transition: Option<Transition>,

    // Reusable gradient (no-image background) + path-keyed cache of decoded
    // backgrounds, so re-selecting a background is instant.
    gradient_bg: Arc<dyn BackgroundSource>,
    bg_cache: HashMap<PathBuf, Arc<dyn BackgroundSource>>,
}

impl Gpu {
    pub async fn new(window: Arc<Window>) -> Result<Gpu> {
        let size = window.inner_size();
        let (width, height) = (size.width.max(1), size.height.max(1));

        // PRIMARY = Metal (macOS) / DX12 / Vulkan — the cross-platform set we want.
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            ..Default::default()
        });

        let surface = instance
            .create_surface(window.clone())
            .context("create_surface")?;

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .context("no compatible GPU adapter found")?;

        let info = adapter.get_info();
        log::info!(
            "GPU adapter: {} ({:?}, backend {:?})",
            info.name,
            info.device_type,
            info.backend
        );

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("lumen-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::Performance,
                trace: wgpu::Trace::Off,
            })
            .await
            .context("request_device")?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let background_pass = BackgroundPass::new(&device, format);
        let box_fill_pass = BoxFillPass::new(&device, format);
        let text = TextLayer::new(&device, &queue, format);
        let blend_pass = BlendPass::new(&device, format);

        let target_a = make_target(&device, width, height, format);
        let target_b = make_target(&device, width, height, format);

        let gradient_bg: Arc<dyn BackgroundSource> =
            Arc::new(ImageBackground::gradient(&device, &queue));
        let live = SlideContent {
            background: gradient_bg.clone(),
            boxes: Vec::new(),
        };

        Ok(Gpu {
            _window: window,
            surface,
            device,
            queue,
            config,
            background_pass,
            box_fill_pass,
            text,
            blend_pass,
            target_a,
            target_b,
            live,
            transition: None,
            gradient_bg,
            bg_cache: HashMap::new(),
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.ensure_targets(width, height);
    }

    /// True while an animated crossfade is in flight — the app uses this to drive
    /// continuous redraws only during the transition (idle stays low-power).
    pub fn is_animating(&self) -> bool {
        self.transition.as_ref().is_some_and(|t| t.is_animating())
    }

    /// Build a slide, decoding `image` synchronously (or using the gradient when
    /// `None`). Used by the standalone CLI viewer; the operator path goes through
    /// the off-thread decode + cache below.
    pub fn build_slide(&self, image: Option<&Path>, boxes: Vec<TextBox>) -> Result<SlideContent> {
        let background: Arc<dyn BackgroundSource> = match image {
            Some(p) => Arc::new(ImageBackground::from_path(&self.device, &self.queue, p)?),
            None => self.gradient_bg.clone(),
        };
        Ok(SlideContent { background, boxes })
    }

    /// A gradient-background slide (no image to decode) — reuses the shared gradient.
    pub fn slide_gradient(&self, boxes: Vec<TextBox>) -> SlideContent {
        SlideContent {
            background: self.gradient_bg.clone(),
            boxes,
        }
    }

    /// If `path`'s background is already decoded, build a slide instantly.
    pub fn cached_slide(&self, path: &Path, boxes: Vec<TextBox>) -> Option<SlideContent> {
        self.bg_cache.get(path).map(|bg| SlideContent {
            background: bg.clone(),
            boxes,
        })
    }

    /// Build a slide from already-decoded pixels (fast GPU upload only) and cache
    /// the background by `path` so future shows of it are instant.
    pub fn build_decoded_slide(
        &mut self,
        path: Option<PathBuf>,
        image: Option<crate::background::DecodedImage>,
        boxes: Vec<TextBox>,
    ) -> SlideContent {
        let background: Arc<dyn BackgroundSource> = match image {
            Some(img) => {
                let bg: Arc<dyn BackgroundSource> =
                    Arc::new(ImageBackground::from_decoded(&self.device, &self.queue, &img));
                if let Some(p) = path {
                    self.bg_cache.insert(p, bg.clone());
                }
                bg
            }
            None => self.gradient_bg.clone(),
        };
        SlideContent { background, boxes }
    }

    /// Make `slide` live, using the given transition.
    pub fn show(&mut self, slide: SlideContent, kind: TransitionKind, duration: Duration) {
        match kind {
            TransitionKind::Cut => {
                self.live = slide;
                self.transition = None;
            }
            TransitionKind::Crossfade => {
                let prev = std::mem::replace(&mut self.live, slide);
                self.transition = Some(Transition {
                    prev,
                    timing: Timing::Animated {
                        start: Instant::now(),
                        duration,
                    },
                });
            }
        }
    }

    /// A black, text-less slide for the "Blank" command.
    pub fn build_blank(&self) -> SlideContent {
        SlideContent {
            background: Arc::new(ImageBackground::solid(&self.device, &self.queue, [0, 0, 0])),
            boxes: Vec::new(),
        }
    }

    /// Remove the text from the live slide, keeping its background ("Clear").
    pub fn clear_text(&mut self) {
        self.live.boxes.clear();
    }

    /// Make `incoming` live with the previous slide pinned behind it at a fixed
    /// mix — used to render a deterministic mid-crossfade snapshot.
    pub fn show_fixed(&mut self, incoming: SlideContent, mix: f32) {
        let prev = std::mem::replace(&mut self.live, incoming);
        self.transition = Some(Transition {
            prev,
            timing: Timing::Fixed(mix),
        });
    }

    // --- Rendering -----------------------------------------------------------

    fn ensure_targets(&mut self, w: u32, h: u32) {
        if self.target_a.0.width() == w && self.target_a.0.height() == h {
            return;
        }
        self.target_a = make_target(&self.device, w, h, self.config.format);
        self.target_b = make_target(&self.device, w, h, self.config.format);
    }

    /// Compose one slide (background -> per-box fills -> text) into `target`.
    /// An associated fn (not `&self`) so the caller can pass disjoint field
    /// borrows: `&mut self.text` alongside `&self.live`/`&self.transition`.
    #[allow(clippy::too_many_arguments)]
    fn compose_slide(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bg_pass: &BackgroundPass,
        box_fill_pass: &BoxFillPass,
        text: &mut TextLayer,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        slide: &SlideContent,
    ) {
        // 1) Background fills the frame.
        bg_pass.render(
            device,
            queue,
            encoder,
            target,
            slide.background.as_ref(),
            size,
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
        );

        // 2) Each box's background fill (rounded rect), behind all text.
        let scale = size.1 as f32 / 1080.0;
        for b in &slide.boxes {
            if let Some(fill) = b.fill {
                box_fill_pass.render(
                    device,
                    queue,
                    encoder,
                    target,
                    b.rect,
                    fill,
                    b.corner_radius * scale,
                    size,
                );
            }
        }

        // 3) All boxes' text in one pass.
        let draw_text = match text.prepare(device, queue, size, &slide.boxes) {
            Ok(()) => text.has_content(),
            Err(e) => {
                log::warn!("text prepare failed: {e:#}");
                false
            }
        };

        if draw_text {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("text-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            text.record(&mut pass);
        }
    }

    /// Build a complete frame into `target`. Shared by on-screen render and the
    /// offscreen PNG snapshot.
    fn render_frame(&mut self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, size: (u32, u32)) {
        let progress = self.transition.as_ref().map(|t| t.progress());

        if let Some(t) = progress {
            if t < 1.0 {
                // Crossfade: render both slides offscreen, then blend.
                self.ensure_targets(size.0, size.1);
                Self::compose_slide(
                    &self.device,
                    &self.queue,
                    &self.background_pass,
                    &self.box_fill_pass,
                    &mut self.text,
                    encoder,
                    &self.target_a.1,
                    size,
                    &self.transition.as_ref().unwrap().prev,
                );
                Self::compose_slide(
                    &self.device,
                    &self.queue,
                    &self.background_pass,
                    &self.box_fill_pass,
                    &mut self.text,
                    encoder,
                    &self.target_b.1,
                    size,
                    &self.live,
                );
                self.blend_pass.render(
                    &self.device,
                    &self.queue,
                    encoder,
                    target,
                    &self.target_a.1,
                    &self.target_b.1,
                    t,
                );
                return;
            }
        }

        // No active transition: render the live slide straight to the target.
        Self::compose_slide(
            &self.device,
            &self.queue,
            &self.background_pass,
            &self.box_fill_pass,
            &mut self.text,
            encoder,
            target,
            size,
            &self.live,
        );
    }

    /// Render one frame to the projection window.
    pub fn render(&mut self) {
        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            Err(e) => {
                log::warn!("surface acquire failed: {e:?}");
                return;
            }
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame-encoder"),
            });

        self.render_frame(&mut encoder, &view, (self.config.width, self.config.height));

        self.queue.submit(std::iter::once(encoder.finish()));
        frame.present();

        // Drop a finished transition so we go back to the cheap direct path.
        if self.transition.as_ref().is_some_and(|t| t.is_finished()) {
            self.transition = None;
        }
    }

    /// Render one frame to an offscreen `w`x`h` texture and save it as a PNG
    /// (headless visual verification).
    pub fn snapshot(&mut self, path: &Path, w: u32, h: u32) -> Result<()> {
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("snapshot-target"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        // copy_texture_to_buffer requires bytes_per_row aligned to 256.
        let unpadded = 4 * w;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = unpadded.div_ceil(align) * align;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("snapshot-readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("snapshot-encoder") });
        self.render_frame(&mut encoder, &view, (w, h));
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            size,
        );
        self.queue.submit(std::iter::once(encoder.finish()));

        let (tx, rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = self.device.poll(wgpu::PollType::Wait);
        rx.recv().context("map_async channel")?.context("buffer map failed")?;

        // De-pad rows; swizzle BGRA->RGBA (macOS/Metal surface format) for the PNG.
        let bgra = matches!(
            self.config.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let mapped = buffer.slice(..).get_mapped_range();
        let mut pixels = Vec::with_capacity((unpadded * h) as usize);
        for row in 0..h {
            let start = (row * padded) as usize;
            let row_bytes = &mapped[start..start + unpadded as usize];
            if bgra {
                for px in row_bytes.chunks_exact(4) {
                    pixels.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            } else {
                pixels.extend_from_slice(row_bytes);
            }
        }
        drop(mapped);
        buffer.unmap();

        image::save_buffer(path, &pixels, w, h, image::ExtendedColorType::Rgba8)
            .with_context(|| format!("writing snapshot {}", path.display()))?;
        log::info!("wrote snapshot {} ({w}x{h})", path.display());
        Ok(())
    }
}

fn make_target(device: &wgpu::Device, w: u32, h: u32, format: wgpu::TextureFormat) -> Target {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("slide-offscreen"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}
