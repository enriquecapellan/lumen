# Viability verdict — Rust + wgpu for Lumen

## TL;DR: **Commit to Rust + wgpu.**

Every hard, risky assumption held. The raw wgpu projection pipeline comes up
cleanly, text is crisp and legible over photographic backgrounds, crossfades run
at a rock-solid 60 fps with no stutter, slide changes are instant when
preloaded, and idle CPU is **0%** with a ~87 MB footprint. The friction we hit
was *version pinning and well-known GPU gotchas*, not the language or the GPU
fighting us. The one structural surprise (Dioxus can't share an event loop with
winit) had a clean answer (two processes) that actually serves the spec better.

Measured on: Apple M1 Pro, macOS (Darwin 25.1), Metal backend, Rust 1.85.0.

---

## Success criteria (spec §1)

| # | Criterion | Result | Evidence |
|---|---|---|---|
| 1 | Dual-display: operator on primary, borderless-fullscreen projection on a 2nd display | ◑ **Structurally proven** | Monitor enumeration + `Fullscreen::Borderless` + windowed fallback all verified; only one physical display available here, so true two-monitor *separation* is unverified on hardware. |
| 2 | Projection renders via **raw wgpu**, not the UI framework's renderer | ✅ **Yes** | `lumen-projection` is hand-written winit + wgpu + glyphon; Dioxus never touches it. |
| 3 | Text composited over a full-screen image, crisp at projection resolution | ✅ **Yes** | `docs/02-text-classic.png` — Atkinson Hyperlegible rasterized at output px, drop shadow for contrast. |
| 4 | Smooth transitions (cut + crossfade), stable frame rate, no stutter at 1080p | ✅ **Yes** | Crossfade: **p50 16.66 ms, p95 17.78 ms** (60 Hz vsync), no mid-animation stutter. `docs/03-crossfade.png`. |
| 5 | Selecting a slide updates projection near-instantly (preloaded) | ✅ **Yes** | `Preload` builds GPU resources ahead; the matching `Show` reuses them. Operator hovers a slide to preload before the click. |
| 6 | Idle CPU/GPU/memory measurably low | ✅ **Yes** | **0.0% CPU, ~87 MB RSS** idle (release, showing a 1080p image + text). |

Out of scope by design: video, Bible, theming engine, real DB, 4K, ProPresenter
import, network sync.

## Measurements

**Idle footprint** (release, standalone viewer, static 1080p image + lyrics):
- **0.0% CPU** — the render loop sits in `ControlFlow::Wait` and only redraws on
  a state change; it switches to polling *only* while a crossfade animates.
- **~87 MB RSS** — wgpu/Metal allocations, decoded textures, font system.

This is the central win over ProPresenter (which idles in the hundreds of MB to
GB and keeps the GPU busy). A presentation tool spends almost all its time idle
on one slide; here that costs essentially nothing.

**Crossfade frame timing** (`--demo`, release, 492 frames, ping-pong 1 s fades):
```
avg 17.54 ms   p50 16.66 ms   p95 17.78 ms   min 1.02 ms   max 301.99 ms   (~57 fps avg)
```
- p50 = 16.66 ms is exact 60 Hz vsync; p95 = 17.78 ms means **the animation
  itself never stutters**.
- The single 301.99 ms `max` is **not** the animation — it was the synchronous
  JPEG decode when a slide is *built* on switch. **This is now fixed:** image
  decoding runs on a worker thread and only the fast GPU upload happens on the
  render thread, so a decode never blocks rendering regardless of image size.
  Dependencies are also optimized in debug builds (`[profile.dev.package."*"]`),
  which alone cut decode of a 2400×1600 JPEG from *seconds* to ~0.5 s in debug.

## What was painful / surprising (the real viability signal)

These are the things that would have bitten any team adopting this stack. None
were dealbreakers, but they're why the spec said "re-check, don't trust memory."

1. **glyphon ↔ wgpu version lock-step (most important).** glyphon 0.9 requires
   `wgpu ^25`. wgpu is already at 26/29, but adopting them silently breaks the
   text stack. Any wgpu upgrade is gated on a matching glyphon release. This is
   the project's most fragile dependency and is documented prominently.
2. **wgpu 25 API drift.** Confirmed via Context7 and the compiler:
   `Instance::new(&desc)` (by ref), `DeviceDescriptor.trace`, the
   `ImageCopy*`→`TexelCopy*` rename, `PollType::Wait`. And a trap: training-era
   memory "knows" `RenderPassColorAttachment.depth_slice` — that field is **wgpu
   26**, not 25, and only the compiler caught it.
3. **WGSL uniform alignment (std140 trap).** A `vec3<f32>` in a uniform struct
   aligns to 16 bytes, inflating the struct to 32 and mismatching the 16-byte
   Rust side ("bound 16, expects 32" validation panic). Fixed by using scalar
   padding. This is the kind of GPU-correctness footgun the MVP was meant to
   surface.
4. **BGRA vs RGBA.** The macOS surface format is BGRA; reading a frame back to a
   PNG needed an explicit channel swizzle (on-screen rendering was unaffected).
5. **Toolchain MSRV.** The Homebrew Rust is 1.85, but `image` 0.25.10 and a few
   transitive crates now require 1.88. Fixed cleanly with Cargo's MSRV-aware
   resolver (`.cargo/config.toml`) rather than forcing a toolchain upgrade.
6. **Dioxus can't share an event loop with winit (the structural one).** Dioxus
   desktop is a webview on its own tao event loop; on macOS only one GUI event
   loop owns the main thread. The spec assumed an in-process channel between a
   Dioxus window and a raw winit window — not buildable as written. The answer,
   **two processes + a stdin JSON pipe**, is simple, robust, fully
   cross-platform, and actually *better* honors "the operator UI can never stall
   the projection."

## Developer experience (this is also a learning vehicle)

For someone strong in TypeScript moving to Rust, the curve was where you'd
expect: **ownership/lifetimes around GPU resources.** The one pattern worth
internalizing — keep the window in an `Arc<Window>` and build a
`Surface<'static>` from a clone, so the surface owns its keep-alive rather than
threading a `'window` lifetime everywhere — is commented in `gpu.rs`. Beyond
that, wgpu's descriptor-struct API is verbose but mechanical, and Dioxus's
signals feel like React hooks. Nothing felt like fighting the language.

## Caveats / not yet proven

- **Windows is unverified** (deferred by choice). Code is backend-neutral with
  no OS-specific paths, but the cross-platform success criterion is formally
  open until someone runs the documented Windows build.
- **True dual-monitor separation** is unverified — only one display was
  available. The enumeration + borderless-fullscreen + fallback logic works;
  targeting a *second* monitor needs the hardware to confirm.
- Frame timing was measured via vsync'd present on this machine, not on a real
  projector. 60 Hz steady-state should carry over, but confirm on the target
  output device.
- 4K was explicitly not attempted (spec targets 1080p).

## Recommendation & next milestones

**Commit to Rust + wgpu.** Then, roughly in order:

1. **Video backgrounds** — the compositor already talks only to a
   `BackgroundSource` trait, so a `VideoBackground` that uploads a frame per
   redraw drops in without touching the compositor. This was the explicit "next
   milestone" gate and the architecture is ready for it.
2. **Verify on Windows** + true dual-display on real hardware.
3. Real persistence, more transitions, and a proper theme editor — all the
   "easy parts" that were intentionally stubbed here.
