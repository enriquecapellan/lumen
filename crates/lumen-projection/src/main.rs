//! `lumen-projection` — the raw winit + wgpu + glyphon renderer.
//!
//! This binary owns the GPU pipeline end to end. It can run two ways:
//! - **standalone** (for de-risking gates 1–3, 6): just opens a window. Later
//!   gates add CLI flags (`--image`, `--text`, `--demo`).
//! - **driven** (Gate 4+): launched as a child of `lumen-operator`, reading
//!   newline-delimited JSON [`lumen_core::Command`]s from stdin.

mod app;
mod background;
mod background_pass;
mod blend_pass;
mod box_fill_pass;
mod gpu;
mod slide;
mod text;

use std::path::PathBuf;

use anyhow::Result;
use lumen_core::{Command, TextBox};
use winit::event_loop::{ControlFlow, EventLoop};

use app::{App, AppEvent, Startup};

/// Dev/standalone options. The operator-driven path ignores these and sends
/// commands over stdin instead.
fn parse_args() -> Startup {
    let mut startup = Startup::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--image" => startup.image = args.next().map(PathBuf::from),
            // A single lyric text box; lines separated by literal "\n".
            "--text" => {
                if let Some(t) = args.next() {
                    startup.boxes = vec![TextBox::lyric(t.replace("\\n", "\n"))];
                }
            }
            // A JSON array of TextBox (for headless multi-box snapshots).
            "--slide-json" => {
                if let Some(path) = args.next() {
                    match std::fs::read_to_string(&path)
                        .map_err(anyhow::Error::from)
                        .and_then(|s| Ok(serde_json::from_str::<Vec<TextBox>>(&s)?))
                    {
                        Ok(boxes) => startup.boxes = boxes,
                        Err(e) => log::error!("--slide-json {path}: {e:#}"),
                    }
                }
            }
            "--demo" => startup.demo = true,
            "--snapshot" => startup.snapshot = args.next().map(PathBuf::from),
            "--image2" => startup.image2 = args.next().map(PathBuf::from),
            "--mix" => {
                if let Some(m) = args.next().and_then(|s| s.parse::<f32>().ok()) {
                    startup.mix = m.clamp(0.0, 1.0);
                }
            }
            other => log::warn!("ignoring unknown argument: {other}"),
        }
    }
    startup
}

fn main() -> Result<()> {
    // winit and wgpu log through the `log` crate. Default to warnings; bump with
    // e.g. `RUST_LOG=lumen_projection=debug,wgpu_core=warn`.
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,lumen_projection=info"),
    )
    .init();

    let startup = parse_args();
    // "Driven" = launched by the operator with no display args, reading commands
    // from stdin. Any display arg (--image/--text/--demo/--snapshot) means we're
    // a standalone viewer and should NOT consume stdin.
    let standalone = startup.demo
        || startup.snapshot.is_some()
        || startup.image.is_some()
        || !startup.boxes.is_empty();

    // `with_user_event` lets the stdin reader thread push `AppEvent`s into the
    // loop via an `EventLoopProxy`.
    let event_loop = EventLoop::<AppEvent>::with_user_event().build()?;

    // Redraw on demand, not continuously. We only switch to polling while a
    // transition is animating (Gate 6). Idle low-power behavior is a core
    // viability criterion, so we do NOT spin the GPU at vsync when nothing moves.
    event_loop.set_control_flow(ControlFlow::Wait);

    // The app uses this proxy to post decoded slides back from worker threads.
    let proxy = event_loop.create_proxy();

    // Operator-driven path: read newline-delimited JSON commands from stdin on a
    // background thread and forward them into the loop. Skipped for the demo /
    // snapshot dev modes (they own the content themselves).
    if !standalone {
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            let stdin = std::io::stdin();
            for cmd in Command::read_lines(stdin.lock()) {
                match cmd {
                    Ok(c) => {
                        // Err means the loop has exited; stop reading.
                        if proxy.send_event(AppEvent::Command(c)).is_err() {
                            break;
                        }
                    }
                    Err(e) => log::warn!("ignoring malformed command: {e}"),
                }
            }
            // stdin closed = the operator process went away. Ask the projection
            // to quit too, so closing the operator closes the projection window.
            log::debug!("stdin closed; requesting projection quit");
            let _ = proxy.send_event(AppEvent::Command(Command::Quit));
        });
    }

    let mut app = App::new(startup, proxy);
    event_loop.run_app(&mut app)?;
    Ok(())
}
