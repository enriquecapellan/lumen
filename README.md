# Lumen

A lightweight, cross-platform church presentation app — **viability MVP**.

This is a technical probe, not a product. It exists to answer one question:
**is Rust + wgpu a viable foundation for a ProPresenter-style presentation app?**
See [`VIABILITY.md`](VIABILITY.md) for the verdict and measurements, and
[`PROJECT_SPEC.md`](PROJECT_SPEC.md) for the original brief.

The risky parts are built for real: a raw wgpu projection pipeline, crisp text
over images, smooth crossfades, dual-display output, and a Dioxus operator UI
that drives the projection over IPC. The easy parts (song library, editor) are
intentionally minimal.

| Background (cover-fit) | Lyrics + drop shadow | Canvas of text boxes |
|---|---|---|
| ![bg](docs/01-background.png) | ![text](docs/02-text-classic.png) | ![boxes](docs/04-canvas-boxes.png) |

Slides are a **canvas of text boxes** — each freely positioned and sized, with
its own fill/background, font, color, alignment, and shadow. Edit them on a
drag-and-resize board in the operator.

## Architecture

Two **separate processes** talking over a pipe — not one process with two
windows. Dioxus desktop is a webview on its own event loop, and on macOS only
one GUI event loop can own the main thread, so the operator and the raw
winit+wgpu projection window cannot share a process. Splitting them also means
the operator UI can never stall the projection (the spec's core requirement).

```
┌─ lumen-operator (process 1) ─┐                  ┌─ lumen-projection (process 2) ─┐
│ Dioxus webview control UI    │  newline JSON     │ winit + wgpu + glyphon          │
│ song list / slide grid /     │  ──────────────►  │ raw render pipeline             │
│ editor / transition picker   │  (child's stdin)  │ background + text + crossfade   │
└──────────────────────────────┘                  └─────────────────────────────────┘
                          shared: lumen-core (data model + Command protocol)
```

The operator spawns the projection binary as a child process and writes
`Command`s (one JSON object per line) to its stdin. Commands: `Preload`, `Show`,
`SetTransition`, `Blank`, `Clear`, `SetProjectionMonitor`, `Ping`, `Quit`.

## Prerequisites

- **Rust** (the repo pins `1.85.0` in `rust-toolchain.toml`; newer is fine).
  - If you use **rustup**, the toolchain is picked up automatically.
  - A **Homebrew** `rustc` ignores `rust-toolchain.toml`; `1.85` works but
    rustup is recommended for reproducibility (`rustup default 1.85.0`).
- The repo enables Cargo's **MSRV-aware resolver** (`.cargo/config.toml`) so
  dependencies resolve to versions that build on 1.85 even though some newer
  releases now require 1.88+. Exact versions are locked in `Cargo.lock`.
- macOS: nothing else (Metal + system WebKit are built in).
- Windows (see *Cross-platform status*): a recent MSVC toolchain.

## Build & run

```bash
cargo build              # builds all three crates
cargo run -p lumen-operator   # launches the operator; it spawns the projection
```

`cargo run -p lumen-operator` opens the control window and automatically starts
the projection window. Click a slide to send it live.

### Operator controls
- **Songs** (left) — pick a song to see its slides as thumbnails.
- **Browse / Edit** (header) — Browse shows the slide thumbnail grid (click a
  thumbnail to **project it live**, double-click to jump into editing it); Edit
  shows the drag-and-resize canvas for the selected slide.
- **Backgrounds library** (bottom strip) — the background is a single global
  layer. Click a thumbnail to make it the **active background** — it shows on the
  projector instantly, behind whatever text is live. **+ Import** copies image
  files into a managed `backgrounds/` folder next to the library. The **None**
  tile clears the background (gradient).
- **Edit mode** — drag a text box to move, pull the handles to resize,
  **double-click a box to edit its text inline**, **+ Text box** / **Delete
  box**, and the right **properties panel** for font size, color, bold, shadow,
  alignment, and a per-box **fill** (color, opacity, corner radius, padding) with
  **Lyric** / **Lower third** presets.
- **Cut / Crossfade** — transition for the next slide change (background swaps
  are always instant).
- **Projector: shown / hidden** — show or hide the projection window from the
  operator (e.g. while setting up before a service).
- **Output: Display 1 / Display 2 / Windowed** — choose the projection display
  (borderless fullscreen; falls back to windowed if that display isn't present).
- **Blank / Clear** — fade to black / remove text but keep the background.
- **Save** writes everything to `lumen-library.json`. Older libraries (plain
  lines, per-slide backgrounds) are migrated automatically — backgrounds fold
  into the library and the old default becomes the active one.

### Running the projection standalone (dev / no operator)

The projection binary is also a self-contained viewer, handy for development:

```bash
# Show an image with lyrics
cargo run -p lumen-projection -- --image assets/backgrounds/mountains.jpg \
    --text 'Amazing grace! how sweet the sound,\nThat saved a wretch like me!'

# Render an arbitrary multi-box slide from a JSON file (array of TextBox)
cargo run -p lumen-projection -- --image assets/backgrounds/mountains.jpg --slide-json slide.json --snapshot out.png

# Ping-pong crossfade demo that prints frame-timing stats, then exits
cargo run --release -p lumen-projection -- --demo --image assets/backgrounds/worship.jpg

# Headless: render one frame to a PNG and exit (used for the docs/ images)
cargo run -p lumen-projection -- --image assets/backgrounds/mountains.jpg --text '...' --snapshot out.png

# Headless mid-crossfade snapshot between two images at a fixed mix
cargo run -p lumen-projection -- --image a.jpg --image2 b.jpg --mix 0.5 --text '...' --snapshot out.png
```

`LUMEN_SELFTEST=1` makes the projection render one frame and exit — a headless
"does wgpu come up on this backend?" check.

## Pinned dependency versions

Versions were confirmed against current docs via the Context7 MCP before
implementing, and are locked in `Cargo.lock`.

| Crate | Version | Note |
|---|---|---|
| wgpu | 25.0.2 | **Pinned to 25.x** — glyphon 0.9 requires `wgpu ^25`. wgpu 26/29 exist but break the text stack. |
| winit | 0.30.13 | `ApplicationHandler` API. |
| glyphon | 0.9.0 | Text rendering (pulls cosmic-text 0.14). |
| image | 0.25.9 | PNG/JPEG decode (0.25.10 needs Rust 1.88). |
| dioxus | 0.6 | Operator UI (`desktop` feature, webview). |

> The most fragile pin is **glyphon ↔ wgpu**: any future wgpu bump is gated on a
> matching glyphon release. Do not raise wgpu past 25.x without checking glyphon.

## Project layout

```
crates/
  lumen-core/        # data model (Song/Slide/Theme/Library) + Command protocol + JSON I/O
  lumen-projection/  # winit + wgpu + glyphon renderer (owns the GPU). The risky crate.
    src/shaders/     # WGSL: background (cover-fit), scrim, blend (crossfade)
  lumen-operator/    # Dioxus desktop control UI; spawns + drives the projection
assets/
  fonts/             # Atkinson Hyperlegible (OFL) — embedded in the binary
  backgrounds/       # sample photos
docs/                # verification snapshots
```

## Cross-platform status

- **macOS (Apple Silicon):** built, run, and measured. Verified backend: Metal.
- **Windows 10/11:** **not yet verified.** The code is deliberately
  backend-neutral (wgpu picks DX12/Vulkan; no OS-specific code). The intended
  Windows path: install rustup + the MSVC toolchain, then `cargo run -p
  lumen-operator`. This remains the one success criterion not yet demonstrated
  (see `VIABILITY.md`).

## Licensing of bundled assets

- **Atkinson Hyperlegible** font — SIL Open Font License (`assets/fonts/OFL.txt`).
  Chosen because it's designed for legibility, which suits projected lyrics.
- Sample background photos are from Lorem Picsum (Unsplash), free to use; they
  are demo content only.
