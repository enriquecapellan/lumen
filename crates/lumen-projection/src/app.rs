//! The winit application: window lifecycle + event routing + the redraw policy.
//!
//! Redraw policy matters for viability: we sit in `ControlFlow::Wait` (redraw
//! only on demand) and switch to `Poll` *only* while a crossfade is animating,
//! so idle CPU/GPU stays near zero. The `--demo` mode ping-pongs crossfades and
//! records frame intervals so we can report real timing numbers.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lumen_core::{Command, SlidePayload, TextBox, TransitionKind};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::window::{Window, WindowId};

use crate::background::{decode_image, DecodedImage};
use crate::gpu::Gpu;
use crate::slide::SlideContent;

/// Standalone startup options parsed from the CLI (see `main::parse_args`).
/// `boxes` is built from `--text` (one lyric box) or `--slide-json` (a JSON
/// array of `TextBox`).
pub struct Startup {
    pub image: Option<PathBuf>,
    pub boxes: Vec<TextBox>,
    pub demo: bool,
    /// Render one frame to this PNG path and exit (headless visual check).
    pub snapshot: Option<PathBuf>,
    /// Second image — when set with `--snapshot`, captures a mid-crossfade frame
    /// between `image` (no text) and `image2` (with text) at `mix`.
    pub image2: Option<PathBuf>,
    pub mix: f32,
}

impl Default for Startup {
    fn default() -> Self {
        Startup {
            image: None,
            boxes: Vec::new(),
            demo: false,
            snapshot: None,
            image2: None,
            mix: 1.0,
        }
    }
}

/// A slide described by its inputs, so the demo can rebuild GPU resources on
/// each switch (`SlideContent` itself isn't cloneable — it owns GPU handles).
struct SlideDesc {
    image: Option<PathBuf>,
    boxes: Vec<TextBox>,
}

/// Demo state: ping-pong two slides via crossfade, timing every frame.
struct Demo {
    a: SlideDesc,
    b: SlideDesc,
    showing_b: bool,
    switches: u32,
    max_switches: u32,
    deltas_ms: Vec<f32>,
    last_frame: Option<Instant>,
    last_switch: Instant,
}

impl Demo {
    fn new(image: Option<PathBuf>) -> Demo {
        Demo {
            a: SlideDesc {
                image: None,
                boxes: vec![TextBox::lyric(
                    "Be Thou my Vision, O Lord of my heart;\nNaught be all else to me, save that Thou art;",
                )],
            },
            b: SlideDesc {
                image,
                boxes: vec![TextBox::lower_third("It is well, it is well,\nwith my soul.")],
            },
            showing_b: false,
            switches: 0,
            max_switches: 8,
            deltas_ms: Vec::new(),
            last_frame: None,
            last_switch: Instant::now(),
        }
    }
}

pub struct App {
    window: Option<Arc<Window>>,
    gpu: Option<Gpu>,
    startup: Startup,
    demo: Option<Demo>,
    /// Headless verification (`LUMEN_SELFTEST=1`): render one frame and exit.
    selftest: bool,

    // Operator-driven state (Gate 4).
    transition_kind: TransitionKind,
    transition_dur: Duration,
    /// A slide prepared by `Preload` so the matching `Show` is instant (no decode
    /// hitch). Keyed so a stale preload is simply ignored.
    preloaded: Option<(String, SlideContent)>,
    /// Key currently being decoded for preload, to avoid duplicate work on
    /// repeated hovers of the same slide.
    preloading: Option<String>,
    /// Monotonic counter for show requests; a decoded `Show` only applies if it's
    /// still the latest (so fast clicking doesn't flash a stale slide).
    show_seq: u64,
    /// Lets worker threads post decoded slides back into the event loop.
    proxy: EventLoopProxy<AppEvent>,
}

impl App {
    pub fn new(startup: Startup, proxy: EventLoopProxy<AppEvent>) -> Self {
        App {
            window: None,
            gpu: None,
            startup,
            demo: None,
            selftest: std::env::var_os("LUMEN_SELFTEST").is_some(),
            transition_kind: TransitionKind::Crossfade,
            transition_dur: Duration::from_millis(400),
            preloaded: None,
            preloading: None,
            show_seq: 0,
            proxy,
        }
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return; // `resumed` can fire more than once.
        }

        let attrs = Window::default_attributes()
            .with_title("Lumen — Projection")
            .with_inner_size(LogicalSize::new(1280.0, 720.0));
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create projection window"),
        );

        let mut gpu = pollster::block_on(Gpu::new(window.clone()))
            .expect("failed to initialize wgpu");

        // Initial live slide. In the image2 snapshot case, slide A carries no
        // text so the incoming text clearly fades in over the blend.
        let a_boxes = if self.startup.image2.is_some() {
            Vec::new()
        } else {
            self.startup.boxes.clone()
        };
        let live = gpu
            .build_slide(self.startup.image.as_deref(), a_boxes)
            .unwrap_or_else(|e| {
                log::warn!("background image failed: {e:#}; using gradient");
                gpu.build_slide(None, self.startup.boxes.clone())
                    .expect("gradient slide")
            });
        gpu.show(live, TransitionKind::Cut, Duration::ZERO);

        // Mid-crossfade snapshot between image and image2.
        if let Some(img2) = self.startup.image2.clone() {
            match gpu.build_slide(Some(&img2), self.startup.boxes.clone()) {
                Ok(b) => gpu.show_fixed(b, self.startup.mix),
                Err(e) => log::warn!("image2 failed: {e:#}"),
            }
        }

        // Demo overrides static content with its own slide A.
        if self.startup.demo {
            let demo = Demo::new(self.startup.image.clone());
            if let Ok(slide) = gpu.build_slide(demo.a.image.as_deref(), demo.a.boxes.clone()) {
                gpu.show(slide, TransitionKind::Cut, Duration::ZERO);
            }
            self.demo = Some(demo);
        }

        // Headless snapshot: render to PNG and exit.
        if let Some(path) = self.startup.snapshot.clone() {
            if let Err(e) = gpu.snapshot(&path, 1920, 1080) {
                log::error!("snapshot failed: {e:#}");
            }
            self.window = Some(window);
            self.gpu = Some(gpu);
            event_loop.exit();
            return;
        }

        self.window = Some(window);
        self.gpu = Some(gpu);

        if self.selftest {
            self.gpu.as_mut().unwrap().render();
            log::info!("selftest: first frame presented, exiting");
            event_loop.exit();
            return;
        }

        self.window.as_ref().unwrap().request_redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(gpu) = self.gpu.as_mut() else { return };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => gpu.resize(size.width, size.height),
            WindowEvent::RedrawRequested => {
                if let Some(demo) = self.demo.as_mut() {
                    let now = Instant::now();
                    if let Some(prev) = demo.last_frame {
                        demo.deltas_ms.push((now - prev).as_secs_f32() * 1000.0);
                    }
                    demo.last_frame = Some(now);
                }
                gpu.render();
            }
            _ => {}
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::Command(cmd) => self.handle_command(event_loop, cmd),
            AppEvent::Decoded(slide) => self.handle_decoded(*slide),
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(gpu) = self.gpu.as_ref() else { return };
        let animating = gpu.is_animating();

        if self.demo.is_some() {
            self.drive_demo(event_loop, animating);
            return;
        }

        // Normal idle policy: poll+redraw only while a crossfade animates.
        if animating {
            event_loop.set_control_flow(ControlFlow::Poll);
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

impl App {
    fn handle_command(&mut self, event_loop: &ActiveEventLoop, cmd: Command) {
        log::debug!("command: {cmd:?}");
        match cmd {
            // Control commands work regardless of GPU readiness.
            Command::Quit => event_loop.exit(),
            Command::Ping => log::info!("pong"),
            Command::SetTransition { kind, duration_ms } => {
                self.transition_kind = kind;
                self.transition_dur = Duration::from_millis(duration_ms as u64);
            }
            Command::SetProjectionMonitor(idx) => {
                let Some(window) = self.window.as_ref() else { return };
                let monitors: Vec<_> = event_loop.available_monitors().collect();
                if let Some(monitor) = monitors.get(idx) {
                    log::info!(
                        "projection -> monitor {idx} ({})",
                        monitor.name().unwrap_or_else(|| "unnamed".into())
                    );
                    // Borderless fullscreen on the chosen display.
                    window.set_fullscreen(Some(winit::window::Fullscreen::Borderless(Some(
                        monitor.clone(),
                    ))));
                } else {
                    // Out of range (e.g. only one display attached) -> windowed.
                    log::info!(
                        "monitor {idx} unavailable ({} attached); going windowed",
                        monitors.len()
                    );
                    window.set_fullscreen(None);
                }
                self.request_redraw();
            }
            Command::SetProjectionVisible(visible) => {
                if let Some(w) = &self.window {
                    w.set_visible(visible);
                    if visible {
                        self.request_redraw();
                    }
                }
            }

            // Content commands need the GPU. A background is built instantly if it
            // has no image or its image is already cached; otherwise it decodes on
            // a worker thread (see `spawn_decode`) so it never blocks rendering.
            Command::Preload(p) => {
                let have = matches!(&self.preloaded, Some((k, _)) if *k == p.key);
                let pending = self.preloading.as_deref() == Some(p.key.as_str());
                if have || pending || self.gpu.is_none() {
                    return;
                }
                if let Some(slide) = self.try_sync_slide(&p) {
                    self.preloaded = Some((p.key, slide));
                } else {
                    self.preloading = Some(p.key.clone());
                    self.spawn_decode(DecodeTarget::Preload, p);
                }
            }
            Command::Show(p) => {
                if self.gpu.is_none() {
                    return;
                }
                self.show_seq += 1; // supersede any in-flight async show
                if matches!(&self.preloaded, Some((k, _)) if *k == p.key) {
                    let slide = self.preloaded.take().unwrap().1;
                    self.gpu
                        .as_mut()
                        .unwrap()
                        .show(slide, self.transition_kind, self.transition_dur);
                    self.request_redraw();
                } else if let Some(slide) = self.try_sync_slide(&p) {
                    self.gpu
                        .as_mut()
                        .unwrap()
                        .show(slide, self.transition_kind, self.transition_dur);
                    self.request_redraw();
                } else {
                    let seq = self.show_seq;
                    self.spawn_decode(DecodeTarget::Show { seq }, p);
                }
            }
            Command::Blank => {
                self.show_seq += 1; // cancel any pending async show
                if let Some(gpu) = self.gpu.as_mut() {
                    let blank = gpu.build_blank();
                    gpu.show(blank, self.transition_kind, self.transition_dur);
                }
                self.request_redraw();
            }
            Command::Clear => {
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.clear_text();
                }
                self.request_redraw();
            }
        }
    }

    /// Ask for a single redraw (needed so even a Cut shows immediately; a
    /// crossfade then keeps redrawing via `about_to_wait`).
    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    /// Build a slide synchronously if its background needs no decode (no image,
    /// or already cached). Returns `None` when an off-thread decode is required.
    fn try_sync_slide(&self, p: &SlidePayload) -> Option<SlideContent> {
        let gpu = self.gpu.as_ref()?;
        match p.background.as_deref() {
            Some(path) => gpu.cached_slide(path, p.boxes.clone()),
            None => Some(gpu.slide_gradient(p.boxes.clone())),
        }
    }

    /// Decode a slide's image on a worker thread, then post it back to the event
    /// loop for the (fast) GPU upload. This is what keeps the renderer responsive
    /// no matter how large the chosen background image is.
    fn spawn_decode(&self, target: DecodeTarget, payload: SlidePayload) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let bg_path = payload.background.clone();
            let image = match payload.background.as_deref() {
                Some(path) => match decode_image(path) {
                    Ok(img) => Some(img),
                    Err(e) => {
                        log::warn!("background decode failed: {e:#}");
                        None
                    }
                },
                None => None,
            };
            let _ = proxy.send_event(AppEvent::Decoded(Box::new(DecodedSlide {
                target,
                key: payload.key,
                boxes: payload.boxes,
                bg_path,
                image,
            })));
        });
    }

    /// A worker finished decoding: build (and cache) the GPU slide and either
    /// keep it (preload) or make it live (show, unless a newer show superseded it).
    fn handle_decoded(&mut self, d: DecodedSlide) {
        log::debug!(
            "decoded '{}' ({} background)",
            d.key,
            if d.image.is_some() { "image" } else { "gradient" }
        );
        if self.gpu.is_none() {
            return;
        }
        let slide = self
            .gpu
            .as_mut()
            .unwrap()
            .build_decoded_slide(d.bg_path, d.image, d.boxes);
        match d.target {
            DecodeTarget::Preload => {
                if self.preloading.as_deref() == Some(d.key.as_str()) {
                    self.preloading = None;
                }
                self.preloaded = Some((d.key, slide));
            }
            DecodeTarget::Show { seq } => {
                // Drop if a newer show/blank happened while we were decoding.
                if seq != self.show_seq {
                    return;
                }
                self.gpu
                    .as_mut()
                    .unwrap()
                    .show(slide, self.transition_kind, self.transition_dur);
                self.request_redraw();
            }
        }
    }

    fn drive_demo(&mut self, event_loop: &ActiveEventLoop, animating: bool) {
        let demo = self.demo.as_mut().unwrap();

        // Between transitions (after a short dwell), start the next crossfade.
        if !animating && demo.last_switch.elapsed() >= Duration::from_millis(250) {
            if demo.switches >= demo.max_switches {
                report_frame_times(&demo.deltas_ms);
                event_loop.exit();
                return;
            }
            demo.showing_b = !demo.showing_b;
            let desc = if demo.showing_b { &demo.b } else { &demo.a };
            let (img, boxes) = (desc.image.clone(), desc.boxes.clone());
            demo.switches += 1;
            demo.last_switch = Instant::now();

            if let Some(gpu) = self.gpu.as_mut() {
                match gpu.build_slide(img.as_deref(), boxes) {
                    Ok(slide) => {
                        gpu.show(slide, TransitionKind::Crossfade, Duration::from_millis(1000))
                    }
                    Err(e) => log::warn!("demo slide build failed: {e:#}"),
                }
            }
        }

        event_loop.set_control_flow(ControlFlow::Poll);
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}

fn report_frame_times(deltas: &[f32]) {
    if deltas.is_empty() {
        println!("demo: no frames recorded");
        return;
    }
    let mut v = deltas.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    let avg = v.iter().sum::<f32>() / n as f32;
    let p50 = v[n / 2];
    let p95 = v[((n as f32 * 0.95) as usize).min(n - 1)];
    println!(
        "demo frame stats over {n} frames: avg {avg:.2}ms  p50 {p50:.2}ms  p95 {p95:.2}ms  \
         min {:.2}ms  max {:.2}ms  (~{:.0} fps avg)",
        v[0],
        v[n - 1],
        1000.0 / avg
    );
}

/// Events delivered into the winit loop from *outside* the windowing system.
pub enum AppEvent {
    /// An operator command forwarded by the stdin reader thread.
    Command(Command),
    /// A slide whose image finished decoding on a worker thread; ready for the
    /// (fast) GPU upload on the event-loop thread.
    Decoded(Box<DecodedSlide>),
}

/// Whether a decoded slide should be cached for later or shown immediately.
pub enum DecodeTarget {
    Preload,
    /// `seq` lets us drop a stale decode if a newer show happened meanwhile.
    Show { seq: u64 },
}

/// The result of decoding a slide's background off-thread.
pub struct DecodedSlide {
    pub target: DecodeTarget,
    pub key: String,
    pub boxes: Vec<TextBox>,
    /// The background path that was decoded, so it can be cached on arrival.
    pub bg_path: Option<PathBuf>,
    /// `None` = no background image (use the gradient).
    pub image: Option<DecodedImage>,
}
