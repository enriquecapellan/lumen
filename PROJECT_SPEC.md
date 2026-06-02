# Project Spec — "Lumen" (working title): Lightweight Presentation App MVP

> **Purpose of this document:** A scoped, build-ready spec for Claude Code to implement an MVP of a cross-platform church presentation app in Rust + wgpu. The MVP exists to **answer one question: is Rust + wgpu a viable foundation to commit to for this project?** It is a technical viability probe, not a feature-complete product. Build the risky parts well; stub the easy parts.

---

## 0. Prime directive for Claude Code

This is a **viability MVP**. Optimize the build order so the **hardest, riskiest technical assumptions are proven first**. If the GPU/dual-display/compositing pipeline cannot be made smooth, the project is not viable and we want to learn that in week 1 — not after building a song library.

**Before writing any rendering, windowing, or GPU code, use the Context7 MCP to fetch current documentation** for: `wgpu`, `winit`, `dioxus`, `glyphon` (or whichever text-rendering crate is chosen), and any video/image crates used. wgpu's API changes meaningfully between versions; do **not** rely on training-data memory for wgpu, winit, or Dioxus APIs. Resolve the library ID via Context7 and query for the **current** version's API before implementing against it. Pin exact versions in `Cargo.toml` and note them in the README.

If during the build you discover a chosen crate is unmaintained or the API has shifted, **stop and surface it** rather than guessing.

---

## 1. What we are validating (success criteria)

The MVP is a **success** if, on both macOS and Windows, we can demonstrate:

1. A **dual-display** setup: an operator/control window on the primary display and a **borderless fullscreen projection window** on a second display.
2. The projection window renders via **raw wgpu** (not via the UI framework's renderer) — proving we own the GPU pipeline.
3. **Text (song lyrics) composited on top of a full-screen background image**, with crisp, correctly-scaled typography at projection resolution.
4. **Smooth transitions** (crossfade + cut) between slides, running at a stable frame rate with no stutter on 1080p output.
5. Selecting a slide in the operator window updates the projection window **near-instantly** (preloaded, no visible hitch).
6. Idle CPU/GPU/memory footprint is measurably low (this is the whole point vs. ProPresenter — capture a before/after note).

If all six hold and the DX of working in Rust feels sustainable, **the project is viable** and video backgrounds become the next milestone. If transitions stutter or text rendering fights us at every turn, we will have learned that cheaply.

**Explicitly OUT of scope for this MVP:** video backgrounds, Bible support, real Bible data/licensing, theming engine, persistence to a real database, 4K support, song import from ProPresenter, network/Planning-Center sync.

---

## 2. Tech stack (decided)

- **Language:** Rust (stable, latest). Pin the toolchain in `rust-toolchain.toml`.
- **GPU / projection rendering:** **wgpu** (raw, hand-written render pipeline). Cross-platform: Metal on macOS, DX12/Vulkan on Windows.
- **Windowing:** **winit** (multi-window, multi-monitor enumeration, borderless fullscreen on a chosen monitor).
- **Operator/editor UI:** **Dioxus** (React-like, chosen for DX and familiarity). The operator window uses Dioxus; the **projection window is raw wgpu**. These are two separate windows.
- **Text rendering:** **glyphon** (glyph rendering on top of wgpu) is the default recommendation — confirm current version/API via Context7 and use it unless a clearly better-maintained option surfaces. Text quality on the projection output is a first-class success criterion, so do not cut corners here.
- **Image loading:** the `image` crate for decoding PNG/JPEG into textures.
- **Data (MVP):** in-memory + a simple local **JSON or SQLite** file for the song library. Keep it trivial; persistence is not what we're validating.

> Note for Claude Code: The architecturally important decision is that **Dioxus drives the control UI while wgpu independently owns the projection output**, communicating over a channel. Do not try to render the projection output through Dioxus. Prove the raw-wgpu path.

---

## 3. Architecture

Two windows, decoupled, so the operator UI can never block or stutter the projection output:

```
┌─────────────────────────┐         ┌──────────────────────────┐
│   OPERATOR WINDOW        │         │   PROJECTION WINDOW       │
│   (primary display)      │         │   (second display,        │
│   Dioxus UI              │         │    borderless fullscreen) │
│                          │         │   raw wgpu renderer        │
│   - song library list    │         │                           │
│   - slide list           │  ───►   │   - background texture     │
│   - editor               │ channel │   - text overlay (glyphon) │
│   - "go live" / next     │  msgs   │   - transition state        │
│   - transition picker    │         │   - render loop (vsync)     │
└─────────────────────────┘         └──────────────────────────┘
```

- **Communication:** operator → projection via a message channel (e.g. `std::sync::mpsc` or `crossbeam`). Messages like `ShowSlide(SlideId)`, `SetTransition(Kind, duration)`, `Blank`, `Clear`.
- **Threading:** the projection render loop runs independently and redraws on vsync. The UI thread never touches the GPU pipeline directly.
- **Preloading:** when a slide is *selected* (not yet live), its background texture and text layout are prepared so going live is instant.
- **Transitions:** implemented in the projection renderer as a timed blend between an outgoing and incoming frame (two textures + a mix factor animated over the transition duration). Support at minimum: **Cut** (instant) and **Crossfade** (configurable duration, default ~400ms).

---

## 4. Feature scope for the MVP

Build these, at MVP depth:

### 4.1 Song library (minimal)
- A list of songs loaded from a local JSON/SQLite file.
- Each song = title + ordered list of slides; each slide = lines of text.
- CRUD is nice-to-have; **seed with 3–5 real hardcoded songs** so we have content to present immediately. Editing can be basic.

### 4.2 Slide editor (basic)
- Select a song, see its slides, edit the text of a slide, reorder slides.
- No rich text needed — plain multi-line text per slide is enough to validate layout.

### 4.3 Background image support
- Assign a background image (from a local file) to a slide or as a global default.
- Loaded into a wgpu texture, drawn full-screen on the projection window, letterboxed/cover-fit to the output resolution.
- (Video is the *next* milestone — architect the background as a "texture source" trait so a video frame source can be dropped in later without touching the compositor.)

### 4.4 Themes (minimal)
- A simple theme = font, font size, text color, optional drop shadow/outline for legibility over busy backgrounds, text alignment/position.
- One or two presets is enough. The goal is proving text styling renders correctly over images, not a theme editor.

### 4.5 Transitions
- **Cut** and **Crossfade**, selectable in the operator UI, applied on the projection window. (This is the renamed "basic transactions" from the original ask.)

### 4.6 Dual-display output
- Enumerate monitors, let the operator pick which is the projection display, open a borderless fullscreen window there.
- Graceful behavior with only one display attached (projection window can run windowed for dev/testing).

---

## 5. Suggested build order (de-risk first)

Claude Code should build in this sequence and **report viability findings at each gate**:

1. **Window + GPU bring-up.** winit + wgpu: open a window, clear it to a color, confirm Metal (Mac) and DX12/Vulkan (Windows) backends both work. *Gate: does wgpu initialize cleanly on both targets?*
2. **Full-screen textured quad.** Load an image into a texture, draw it cover-fit. *Gate: image renders correctly at 1080p.*
3. **Text over texture.** Integrate glyphon, draw lyric lines over the image with a theme (color, shadow/outline, position). *Gate: text is crisp and legible over a busy image — this is a known hard spot, evaluate honestly.*
4. **Dual window + channel.** Add the Dioxus operator window; wire a channel so a button in the operator window changes what the projection window shows. *Gate: cross-window control works without blocking.*
5. **Second-display fullscreen.** Monitor enumeration + borderless fullscreen on the chosen display. *Gate: real dual-display works.*
6. **Transitions.** Crossfade between two slides via animated mix factor; preload incoming slide. *Gate: smooth, no stutter, stable frame rate.*
7. **Song library + editor.** The easy part, last. JSON/SQLite-backed list, basic editing, seed data.

Capture a short **VIABILITY.md** at the end: frame timings, idle resource use, which steps were painful, and a recommendation — **commit to Rust + wgpu, or reconsider.**

---

## 6. Cross-platform requirements

- Must build and run on **macOS (Apple Silicon)** and **Windows 10/11**.
- Use only crates with working Mac + Windows support; avoid anything platform-locked.
- Document the build/run steps for both platforms in the README.
- Background image decode and the render pipeline must be platform-agnostic (wgpu abstracts the backend; keep our code backend-neutral).
- **Do not** add any macOS-only (AVFoundation/Metal-direct) or Windows-only code in the MVP — the cross-platform abstraction is part of what we're validating.

---

## 7. Deliverables

1. A working Cargo project that builds and runs on Mac and Windows.
2. Operator window (Dioxus) + projection window (wgpu), dual-display.
3. Image backgrounds, lyric text overlay, themes, cut + crossfade transitions, minimal song library/editor with seed data.
4. `README.md` — setup, build, run, and pinned crate versions (with note that versions were confirmed via Context7).
5. `VIABILITY.md` — the verdict on whether Rust + wgpu is the right foundation, with measurements.

---

## 8. Constraints & notes for Claude Code

- **Use Context7 MCP** to pull current docs for wgpu, winit, Dioxus, glyphon, and image before implementing against their APIs. Re-check rather than trusting memory; these APIs drift.
- Keep the background source behind a trait (`BackgroundSource` → produces a texture each frame) so video can be added later without reworking the compositor.
- Prefer clarity over cleverness — this code is also a **learning vehicle** for someone strong in TypeScript moving into Rust. Comment the non-obvious GPU/lifetime/ownership parts and explain *why*, not just *what*.
- Surface, don't paper over, any point where the chosen approach feels like it's fighting the language or the GPU — those are exactly the viability signals we care about.
- Target 1080p output; **do not** attempt 4K (known to choke on the current setup).
