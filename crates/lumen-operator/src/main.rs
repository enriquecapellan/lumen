//! Lumen operator — the Dioxus control UI.
//!
//! Layout: left = songs (Browse) or the current song's slides (Edit); center =
//! slide thumbnails (Browse) or the drag/resize canvas (Edit); bottom = the
//! backgrounds library. The background is a single global layer shown only on
//! the projector — click one in the library to make it active. The left panel
//! and the backgrounds bar are resizable.

mod projection;

use std::io::Cursor;
use std::path::{Path, PathBuf};

use base64::Engine;
use dioxus::prelude::*;
use lumen_core::{
    Command, HAlign, Library, Rect, Shadow, Slide, SlidePayload, Song, TextBox, TransitionKind,
    VAlign,
};

use projection::ProjectionLink;

const LIB_PATH: &str = "lumen-library.json";
const BG_DIR: &str = "backgrounds";
const CANVAS_W: f64 = 768.0;
const CANVAS_H: f64 = 432.0;
const THUMB_W: f64 = 224.0;
const THUMB_H: f64 = 126.0;

fn main() {
    use dioxus::desktop::tao::dpi::LogicalSize;
    use dioxus::desktop::tao::window::WindowBuilder;
    use dioxus::desktop::Config;

    let window = WindowBuilder::new()
        .with_title("Lumen — Operator")
        .with_always_on_top(false)
        .with_inner_size(LogicalSize::new(1340.0, 860.0));

    dioxus::LaunchBuilder::desktop()
        .with_cfg(Config::new().with_window(window))
        .launch(app);
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Browse,
    Edit,
}

#[derive(Clone, Copy, PartialEq)]
enum Handle {
    Move,
    N,
    S,
    E,
    W,
    Nw,
    Ne,
    Sw,
    Se,
}

#[derive(Clone, Copy)]
struct DragState {
    idx: usize,
    handle: Handle,
    start_mouse: (f64, f64),
    start_rect: Rect,
}

/// An in-progress panel resize.
#[derive(Clone, Copy)]
enum Resize {
    Nav { start_x: f64, start_w: f64 },
    Bar { start_y: f64, start_h: f64 },
}

/// Shared signals, so helpers take one `Copy` value.
#[derive(Clone, Copy, PartialEq)]
struct Ui {
    library: Signal<Library>,
    link: Signal<Option<ProjectionLink>>,
    live: Signal<Option<(usize, usize)>>,
    sel_song: Signal<usize>,
    sel_slide: Signal<usize>,
    sel_box: Signal<Option<usize>>,
    xkind: Signal<TransitionKind>,
    xdur: Signal<u32>,
    status: Signal<String>,
}

// --- commands / live control ----------------------------------------------

fn send(mut link: Signal<Option<ProjectionLink>>, cmd: Command) {
    if let Some(l) = link.write().as_mut() {
        l.send(&cmd);
    }
}

/// Project slide `(s, j)` (active background + the slide's boxes) and select it.
fn go_live(mut ui: Ui, s: usize, j: usize) {
    if let Some(p) = ui.library.read().payload(s, j) {
        send(ui.link, Command::SetTransition { kind: ui.xkind.peek().to_owned(), duration_ms: ui.xdur.peek().to_owned() });
        send(ui.link, Command::Show(p));
        ui.live.set(Some((s, j)));
        ui.sel_song.set(s);
        ui.sel_slide.set(j);
        ui.sel_box.set(None);
    }
}

/// Make `path` the active background and push it live immediately (Cut).
fn set_active_bg(mut ui: Ui, path: Option<PathBuf>) {
    ui.library.write().active_background = path;
    let payload = match ui.live.peek().to_owned() {
        Some((s, j)) => ui.library.read().payload(s, j),
        None => Some(SlidePayload {
            key: "bg".into(),
            background: ui.library.read().active_background.clone(),
            boxes: Vec::new(),
        }),
    };
    if let Some(p) = payload {
        send(ui.link, Command::SetTransition { kind: TransitionKind::Cut, duration_ms: 0 });
        send(ui.link, Command::Show(p));
        send(ui.link, Command::SetTransition { kind: ui.xkind.peek().to_owned(), duration_ms: ui.xdur.peek().to_owned() });
    }
}

fn remove_bg(mut ui: Ui, path: PathBuf) {
    let was_active = ui.library.peek().active_background.as_ref() == Some(&path);
    ui.library.write().backgrounds.retain(|p| p != &path);
    if was_active {
        set_active_bg(ui, None);
    }
}

/// If `(s, j)` is live, re-push it (Cut) so an edit shows immediately.
fn reshow_if_live(ui: Ui, s: usize, j: usize) {
    if ui.live.peek().to_owned() == Some((s, j)) {
        if let Some(p) = ui.library.read().payload(s, j) {
            send(ui.link, Command::SetTransition { kind: TransitionKind::Cut, duration_ms: 0 });
            send(ui.link, Command::Show(p));
            send(ui.link, Command::SetTransition { kind: ui.xkind.peek().to_owned(), duration_ms: ui.xdur.peek().to_owned() });
        }
    }
}

/// Mutate the selected box, then refresh the projection if live.
fn with_sel_box(mut ui: Ui, f: impl FnOnce(&mut TextBox)) {
    let (s, j) = (ui.sel_song.peek().to_owned(), ui.sel_slide.peek().to_owned());
    let Some(bi) = ui.sel_box.peek().to_owned() else {
        return;
    };
    {
        let mut lib = ui.library.write();
        if let Some(b) = lib
            .songs
            .get_mut(s)
            .and_then(|so| so.slides.get_mut(j))
            .and_then(|sl| sl.boxes.get_mut(bi))
        {
            f(b);
        }
    }
    reshow_if_live(ui, s, j);
}

// --- song / slide structure ------------------------------------------------

fn add_song(mut library: Signal<Library>, mut sel_song: Signal<usize>, mut sel_slide: Signal<usize>) {
    let idx = {
        let mut lib = library.write();
        lib.songs.push(Song {
            title: "New Song".into(),
            slides: vec![Slide {
                boxes: vec![TextBox::lyric("New slide")],
                background: None,
                lines: Vec::new(),
            }],
        });
        lib.songs.len() - 1
    };
    sel_song.set(idx);
    sel_slide.set(0);
}

fn delete_song(mut library: Signal<Library>, mut sel_song: Signal<usize>, mut sel_slide: Signal<usize>, i: usize) {
    let n = {
        let mut lib = library.write();
        if i < lib.songs.len() {
            lib.songs.remove(i);
        }
        lib.songs.len()
    };
    let cur = sel_song.peek().to_owned();
    if n == 0 {
        sel_song.set(0);
    } else if cur >= n {
        sel_song.set(n - 1);
    }
    sel_slide.set(0);
}

fn add_slide(ui: Ui, mut library: Signal<Library>, mut editing: Signal<Option<usize>>) {
    let (s, j) = (ui.sel_song.peek().to_owned(), ui.sel_slide.peek().to_owned());
    let at = {
        let mut lib = library.write();
        match lib.songs.get_mut(s) {
            Some(song) => {
                let at = (j + 1).min(song.slides.len());
                song.slides.insert(at, Slide { boxes: vec![TextBox::lyric("New slide")], background: None, lines: Vec::new() });
                Some(at)
            }
            None => None,
        }
    };
    if let Some(at) = at {
        ui.sel_slide.clone().set(at);
        ui.sel_box.clone().set(None);
        editing.set(None);
    }
}

/// Move slide `from` to position `to` within song `s`.
fn reorder_slides(mut library: Signal<Library>, s: usize, from: usize, to: usize) {
    if from == to {
        return;
    }
    let mut lib = library.write();
    if let Some(song) = lib.songs.get_mut(s) {
        if from >= song.slides.len() {
            return;
        }
        let slide = song.slides.remove(from);
        let dest = if from < to { to.saturating_sub(1) } else { to };
        song.slides.insert(dest.min(song.slides.len()), slide);
    }
}

// --- drag/resize ------------------------------------------------------------

fn apply_drag(start: Rect, h: Handle, dnx: f32, dny: f32) -> Rect {
    let mut r = start;
    match h {
        Handle::Move => {
            r.x += dnx;
            r.y += dny;
        }
        _ => {
            if matches!(h, Handle::W | Handle::Nw | Handle::Sw) {
                r.x += dnx;
                r.w -= dnx;
            }
            if matches!(h, Handle::E | Handle::Ne | Handle::Se) {
                r.w += dnx;
            }
            if matches!(h, Handle::N | Handle::Nw | Handle::Ne) {
                r.y += dny;
                r.h -= dny;
            }
            if matches!(h, Handle::S | Handle::Sw | Handle::Se) {
                r.h += dny;
            }
        }
    }
    r.clamped()
}

fn start_drag(
    mut drag: Signal<Option<DragState>>,
    mut sel_box: Signal<Option<usize>>,
    i: usize,
    rect: Rect,
    handle: Handle,
    select: bool,
) -> impl FnMut(Event<MouseData>) {
    move |e: Event<MouseData>| {
        e.stop_propagation();
        if select {
            sel_box.set(Some(i));
        }
        let p = e.page_coordinates();
        drag.set(Some(DragState { idx: i, handle, start_mouse: (p.x, p.y), start_rect: rect }));
    }
}

fn start_resize_nav(mut resize: Signal<Option<Resize>>, nav_w: Signal<f64>) -> impl FnMut(Event<MouseData>) {
    move |e: Event<MouseData>| {
        e.stop_propagation();
        resize.set(Some(Resize::Nav { start_x: e.page_coordinates().x, start_w: nav_w.peek().to_owned() }));
    }
}

fn start_resize_bar(mut resize: Signal<Option<Resize>>, bar_h: Signal<f64>) -> impl FnMut(Event<MouseData>) {
    move |e: Event<MouseData>| {
        e.stop_propagation();
        resize.set(Some(Resize::Bar { start_y: e.page_coordinates().y, start_h: bar_h.peek().to_owned() }));
    }
}

fn on_pick_bg(ui: Ui, path: Option<PathBuf>) -> impl FnMut(Event<MouseData>) {
    move |_| set_active_bg(ui, path.clone())
}

fn on_remove_bg(ui: Ui, path: PathBuf) -> impl FnMut(Event<MouseData>) {
    move |e: Event<MouseData>| {
        e.stop_propagation();
        remove_bg(ui, path.clone());
    }
}

// --- color / image helpers --------------------------------------------------

fn to_hex(c: [f32; 4]) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

fn hex_rgb(s: &str) -> [f32; 3] {
    let s = s.trim_start_matches('#');
    let p = |i: usize| {
        s.get(i..i + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .map(|v| v as f32 / 255.0)
            .unwrap_or(1.0)
    };
    [p(0), p(2), p(4)]
}

fn css_rgba(c: [f32; 4]) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("rgba({},{},{},{:.3})", b(c[0]), b(c[1]), b(c[2]), c[3])
}

/// Small downscaled JPEG data URL for the backgrounds strip.
fn make_thumb(path: &Path) -> Option<String> {
    let img = image::open(path).ok()?;
    let thumb = img.thumbnail(320, 180);
    let mut buf: Vec<u8> = Vec::new();
    thumb.write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Jpeg).ok()?;
    Some(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&buf)))
}

/// Pick image file(s) and copy them into the managed `backgrounds/` folder.
async fn import_backgrounds() -> Vec<PathBuf> {
    let files = rfd::AsyncFileDialog::new()
        .set_title("Import background images")
        .add_filter("Images", &["png", "jpg", "jpeg", "webp", "bmp", "gif"])
        .pick_files()
        .await
        .unwrap_or_default();
    let dir = Path::new(BG_DIR);
    let _ = std::fs::create_dir_all(dir);
    let mut out = Vec::new();
    for f in files {
        let src = f.path().to_path_buf();
        let name = src.file_name().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("bg.jpg"));
        let mut dest = dir.join(&name);
        let mut n = 1;
        while dest.exists() {
            let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("bg");
            let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("jpg");
            dest = dir.join(format!("{stem}-{n}.{ext}"));
            n += 1;
        }
        if std::fs::copy(&src, &dest).is_ok() {
            out.push(dest);
        }
    }
    out
}

fn apply_preset(b: &mut TextBox, preset: TextBox) {
    b.font_px = preset.font_px;
    b.line_height = preset.line_height;
    b.color = preset.color;
    b.align = preset.align;
    b.valign = preset.valign;
    b.bold = preset.bold;
    b.fill = preset.fill;
    b.padding = preset.padding;
    b.corner_radius = preset.corner_radius;
    b.shadow = preset.shadow;
}

/// (box_style, text_style) CSS for a text box on a `cw`×`ch` canvas.
fn box_css(b: &TextBox, cw: f64, ch: f64) -> (String, String) {
    let s = (ch / 1080.0) as f32;
    let valign = match b.valign {
        VAlign::Top => "flex-start",
        VAlign::Center => "center",
        VAlign::Bottom => "flex-end",
    };
    let halign = match b.align {
        HAlign::Left => "left",
        HAlign::Center => "center",
        HAlign::Right => "right",
    };
    let fill = match b.fill {
        Some(c) => format!("background:{};", css_rgba(c)),
        None => String::new(),
    };
    let shadow = match b.shadow {
        Some(Shadow { offset, color }) => format!("text-shadow:{:.1}px {:.1}px 2px {};", offset[0] * s, offset[1] * s, css_rgba(color)),
        None => String::new(),
    };
    let box_style = format!(
        "left:{:.1}px;top:{:.1}px;width:{:.1}px;height:{:.1}px;justify-content:{};padding:{:.1}px;border-radius:{:.1}px;{}",
        b.rect.x as f64 * cw, b.rect.y as f64 * ch, b.rect.w as f64 * cw, b.rect.h as f64 * ch,
        valign, b.padding * s, b.corner_radius * s, fill,
    );
    let text_style = format!(
        "text-align:{};font-size:{:.1}px;line-height:{};color:{};font-weight:{};{}",
        halign, b.font_px * s, b.line_height, css_rgba(b.color), if b.bold { "700" } else { "400" }, shadow,
    );
    (box_style, text_style)
}

fn thumb_class(live: bool) -> &'static str {
    if live { "thumb live" } else { "thumb" }
}

fn bgtile_class(active: bool) -> &'static str {
    if active { "bgtile active" } else { "bgtile" }
}

fn slide_preview(sl: &Slide) -> String {
    let line = sl.boxes.iter().find_map(|b| b.text.lines().find(|l| !l.trim().is_empty()));
    match line {
        Some(l) if l.chars().count() > 34 => format!("{}…", l.chars().take(34).collect::<String>()),
        Some(l) => l.to_string(),
        None => "(empty)".to_string(),
    }
}

const CSS: &str = include_str!("style.css");

#[component]
fn app() -> Element {
    let mut library = use_signal(|| Library::load_or_seed(LIB_PATH).unwrap_or_else(|_| Library::seed()));
    let link = use_signal(|| ProjectionLink::spawn().ok());
    let mut sel_song = use_signal(|| 0usize);
    let mut sel_slide = use_signal(|| 0usize);
    let mut sel_box = use_signal(|| Option::<usize>::None);
    let xkind = use_signal(|| TransitionKind::Crossfade);
    let xdur = use_signal(|| 400u32);
    let live = use_signal(|| Option::<(usize, usize)>::None);
    let status = use_signal(String::new);
    let mut mode = use_signal(|| Mode::Browse);
    let mut editing = use_signal(|| Option::<usize>::None);
    let mut renaming = use_signal(|| Option::<usize>::None);
    let mut proj_visible = use_signal(|| true);
    let mut drag = use_signal(|| Option::<DragState>::None);
    let mut drag_slide = use_signal(|| Option::<usize>::None);
    let mut resize = use_signal(|| Option::<Resize>::None);
    let mut nav_w = use_signal(|| 220.0f64);
    let mut bar_h = use_signal(|| 104.0f64);
    let mut bg_thumbs = use_signal(std::collections::HashMap::<PathBuf, String>::new);

    let ui = Ui { library, link, live, sel_song, sel_slide, sel_box, xkind, xdur, status };

    // Lazily build (and cache) a thumbnail for every library background.
    use_effect(move || {
        let bgs = library.read().backgrounds.clone();
        let mut cache = bg_thumbs.write();
        cache.retain(|p, _| bgs.contains(p));
        for p in &bgs {
            if !cache.contains_key(p) {
                cache.insert(p.clone(), make_thumb(p).unwrap_or_default());
            }
        }
    });

    // --- render-time snapshots ---
    let mode_now = mode();
    let s_sel = sel_song();
    let j_sel = sel_slide();
    let live_now = live();
    let kind_now = xkind();
    let status_msg = status();
    let connected = link.read().is_some();
    let proj_on = proj_visible();
    let renaming_now = renaming();
    let nav_px = nav_w();
    let bar_px = bar_h();

    let songs: Vec<String> = library.read().songs.iter().map(|s| s.title.clone()).collect();
    let slide_rows: Vec<(usize, bool, String)> = library
        .read()
        .songs
        .get(s_sel)
        .map(|so| so.slides.iter().enumerate().map(|(j, sl)| (j, j == j_sel, slide_preview(sl))).collect())
        .unwrap_or_default();

    let thumbs: Vec<(usize, bool, Vec<(String, String, String)>)> = library
        .read()
        .songs
        .get(s_sel)
        .map(|so| {
            so.slides
                .iter()
                .enumerate()
                .map(|(j, sl)| {
                    let boxes = sl.boxes.iter().map(|b| {
                        let (bs, ts) = box_css(b, THUMB_W, THUMB_H);
                        (bs, ts, b.text.clone())
                    }).collect();
                    (j, live_now == Some((s_sel, j)), boxes)
                })
                .collect()
        })
        .unwrap_or_default();

    let editing_now = editing();
    let edit_boxes: Vec<(usize, bool, bool, Rect, String, String, String)> = library
        .read()
        .songs
        .get(s_sel)
        .and_then(|so| so.slides.get(j_sel))
        .map(|sl| {
            sl.boxes.iter().enumerate().map(|(i, b)| {
                let (bs, ts) = box_css(b, CANVAS_W, CANVAS_H);
                (i, sel_box() == Some(i), editing_now == Some(i), b.rect, bs, ts, b.text.clone())
            }).collect()
        })
        .unwrap_or_default();
    let cur_box: Option<TextBox> = sel_box().and_then(|bi| {
        library.read().songs.get(s_sel).and_then(|so| so.slides.get(j_sel)).and_then(|sl| sl.boxes.get(bi)).cloned()
    });

    let active = library.read().active_background.clone();
    let bg_items: Vec<(PathBuf, String, bool)> = library
        .read()
        .backgrounds
        .iter()
        .map(|p| (p.clone(), bg_thumbs.read().get(p).cloned().unwrap_or_default(), active.as_ref() == Some(p)))
        .collect();

    rsx! {
        style { {CSS} }
        div { class: "app",
            onmousemove: move |e| {
                if let Some(r) = resize() {
                    let p = e.page_coordinates();
                    match r {
                        Resize::Nav { start_x, start_w } => nav_w.set((start_w + (p.x - start_x)).clamp(150.0, 520.0)),
                        Resize::Bar { start_y, start_h } => bar_h.set((start_h - (p.y - start_y)).clamp(60.0, 380.0)),
                    }
                }
            },
            onmouseup: move |_| { if resize().is_some() { resize.set(None); } },

            header {
                span { class: "title", "✦ Lumen" }
                button { class: if mode_now == Mode::Browse { "on" } else { "" }, onclick: move |_| mode.set(Mode::Browse), "Browse" }
                button { class: if mode_now == Mode::Edit { "on" } else { "" }, onclick: move |_| mode.set(Mode::Edit), "Edit" }
                span { class: "sep" }
                button { class: if kind_now == TransitionKind::Cut { "on" } else { "" }, onclick: move |_| go_set_kind(ui, TransitionKind::Cut), "Cut" }
                button { class: if kind_now == TransitionKind::Crossfade { "on" } else { "" }, onclick: move |_| go_set_kind(ui, TransitionKind::Crossfade), "Crossfade" }
                span { class: "sep" }
                button { class: if proj_on { "on" } else { "" }, onclick: move |_| { let v = !proj_visible(); proj_visible.set(v); send(link, Command::SetProjectionVisible(v)); }, if proj_on { "Projector: shown" } else { "Projector: hidden" } }
                button { onclick: move |_| send(link, Command::SetProjectionMonitor(0)), "Display 1" }
                button { onclick: move |_| send(link, Command::SetProjectionMonitor(1)), "Display 2" }
                button { onclick: move |_| send(link, Command::SetProjectionMonitor(usize::MAX)), "Windowed" }
                div { class: "spacer" }
                button { class: "warn", onclick: move |_| { send(link, Command::Blank); ui.live.clone().set(None); }, "Blank" }
                button { onclick: move |_| send(link, Command::Clear), "Clear" }
                button { class: "on", onclick: move |_| match library.read().save(LIB_PATH) {
                    Ok(()) => ui.status.clone().set(format!("Saved {LIB_PATH}")),
                    Err(e) => ui.status.clone().set(format!("Save failed: {e}")),
                }, "Save" }
                span { style: "margin-left:8px;",
                    span { class: if connected { "dot ok" } else { "dot bad" } }
                    if connected { "live" } else { "no projection" }
                }
            }

            if !connected {
                div { class: "banner", "Projection process not found. Build the workspace (cargo build) and relaunch." }
            }

            div { class: "body",
                // left panel: songs (Browse) or slides (Edit) — resizable
                div { class: "nav", style: "width:{nav_px}px",
                    if mode_now == Mode::Browse {
                        div { class: "navhead", h2 { "Songs" } button { class: "mini", onclick: move |_| add_song(library, sel_song, sel_slide), "+" } }
                        div { class: "scroll",
                            for (i, title) in songs.iter().enumerate() {
                                if renaming_now == Some(i) {
                                    input {
                                        key: "{i}",
                                        class: "rename",
                                        value: "{title}",
                                        autofocus: true,
                                        oninput: move |e| { let v = e.value(); if let Some(so) = library.write().songs.get_mut(i) { so.title = v; } },
                                        onblur: move |_| renaming.set(None),
                                    }
                                } else {
                                    div {
                                        key: "{i}",
                                        class: if i == s_sel { "song sel" } else { "song" },
                                        onclick: move |_| { sel_song.set(i); sel_slide.set(0); sel_box.set(None); editing.set(None); },
                                        ondoubleclick: move |_| renaming.set(Some(i)),
                                        span { class: "rowtext", "{title}" }
                                        span { class: "x", onclick: move |e| { e.stop_propagation(); delete_song(library, sel_song, sel_slide, i); }, "×" }
                                    }
                                }
                            }
                        }
                    } else {
                        div { class: "navhead", h2 { "Slides" } button { class: "mini", onclick: move |_| add_slide(ui, library, editing), "+" } }
                        div { class: "scroll",
                            for (j, selected, preview) in slide_rows.iter().cloned() {
                                div {
                                    key: "{s_sel}-{j}",
                                    class: if selected { "slidebtn sel" } else { "slidebtn" },
                                    draggable: true,
                                    ondragstart: move |_| drag_slide.set(Some(j)),
                                    ondragover: move |e| e.prevent_default(),
                                    ondrop: move |e| { e.prevent_default(); if let Some(from) = drag_slide() { reorder_slides(library, s_sel, from, j); } drag_slide.set(None); },
                                    onclick: move |_| { sel_slide.set(j); sel_box.set(None); editing.set(None); },
                                    ondoubleclick: move |_| go_live(ui, s_sel, j),
                                    span { class: "snum", "{j + 1}" }
                                    span { class: "rowtext", "{preview}" }
                                }
                            }
                        }
                    }
                }
                div { class: "divider-v", onmousedown: start_resize_nav(resize, nav_w) }

                // center stage
                div { class: "stage",
                    if mode_now == Mode::Browse {
                        div { class: "grid",
                            for (j, is_live, boxes) in thumbs.iter().cloned() {
                                div {
                                    key: "{s_sel}-{j}",
                                    class: thumb_class(is_live),
                                    draggable: true,
                                    ondragstart: move |_| drag_slide.set(Some(j)),
                                    ondragover: move |e| e.prevent_default(),
                                    ondrop: move |e| { e.prevent_default(); if let Some(from) = drag_slide() { reorder_slides(library, s_sel, from, j); } drag_slide.set(None); },
                                    onclick: move |_| go_live(ui, s_sel, j),
                                    ondoubleclick: move |_| { sel_slide.set(j); mode.set(Mode::Edit); },
                                    div { class: "tbg ph" }
                                    for (bi, (bs, ts, text)) in boxes.iter().enumerate() {
                                        div { key: "{bi}", class: "tbox ro", style: "{bs}", div { class: "t", style: "{ts}", "{text}" } }
                                    }
                                    span { class: "tnum", "Slide {j + 1}" }
                                }
                            }
                            div { class: "thumb add", onclick: move |_| add_slide(ui, library, editing), div { class: "plus", "+" } }
                        }
                    } else {
                        div { class: "toolbar",
                            button { onclick: move |_| { let mut lib = library.write(); if let Some(sl) = lib.songs.get_mut(s_sel).and_then(|so| so.slides.get_mut(j_sel)) { sl.boxes.push(TextBox::new_default()); let n = sl.boxes.len(); drop(lib); sel_box.set(Some(n - 1)); reshow_if_live(ui, s_sel, j_sel); } }, "+ Text box" }
                            button { class: "warn", disabled: sel_box().is_none(),
                                onclick: move |_| { if let Some(bi) = sel_box() { let mut lib = library.write(); if let Some(sl) = lib.songs.get_mut(s_sel).and_then(|so| so.slides.get_mut(j_sel)) { if bi < sl.boxes.len() { sl.boxes.remove(bi); } } drop(lib); sel_box.set(None); editing.set(None); reshow_if_live(ui, s_sel, j_sel); } },
                                "Delete box"
                            }
                            span { class: "hint", "drag to move · double-click to edit text" }
                        }
                        div {
                            class: "canvas",
                            onmousedown: move |_| { sel_box.set(None); },
                            onmousemove: move |e| {
                                if let Some(d) = drag() {
                                    let p = e.page_coordinates();
                                    let dnx = (p.x - d.start_mouse.0) as f32 / CANVAS_W as f32;
                                    let dny = (p.y - d.start_mouse.1) as f32 / CANVAS_H as f32;
                                    let nr = apply_drag(d.start_rect, d.handle, dnx, dny);
                                    let mut lib = library.write();
                                    if let Some(b) = lib.songs.get_mut(s_sel).and_then(|so| so.slides.get_mut(j_sel)).and_then(|sl| sl.boxes.get_mut(d.idx)) { b.rect = nr; }
                                }
                            },
                            onmouseup: move |_| { if drag().is_some() { drag.set(None); reshow_if_live(ui, s_sel, j_sel); } },
                            onmouseleave: move |_| { if drag().is_some() { drag.set(None); reshow_if_live(ui, s_sel, j_sel); } },

                            div { class: "bg ph" }
                            for (i, selected, is_editing, rect, bs, ts, text) in edit_boxes.iter().cloned() {
                                div {
                                    key: "{i}",
                                    class: if selected { "tbox sel" } else { "tbox" },
                                    style: "{bs}",
                                    onmousedown: start_drag(drag, sel_box, i, rect, Handle::Move, true),
                                    ondoubleclick: move |_| { sel_box.set(Some(i)); editing.set(Some(i)); },
                                    if is_editing {
                                        textarea { class: "inline", style: "{ts}", autofocus: true, value: "{text}",
                                            onmousedown: move |e| e.stop_propagation(),
                                            oninput: move |e| { let v = e.value(); with_sel_box(ui, move |x| x.text = v); },
                                            onblur: move |_| editing.set(None),
                                        }
                                    } else {
                                        div { class: "t", style: "{ts}", "{text}" }
                                    }
                                    if selected && !is_editing {
                                        for (h, cls) in [ (Handle::Nw,"nw"),(Handle::N,"n"),(Handle::Ne,"ne"),(Handle::E,"e"),(Handle::Se,"se"),(Handle::S,"s"),(Handle::Sw,"sw"),(Handle::W,"w") ] {
                                            div { key: "{cls}", class: "handle {cls}", onmousedown: start_drag(drag, sel_box, i, rect, h, false) }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // right: properties (Edit only)
                if mode_now == Mode::Edit {
                    div { class: "props",
                        if let Some(b) = cur_box {
                            Properties { ui, b }
                        } else {
                            div { class: "empty", "Select a text box to format it." }
                        }
                    }
                }
            }

            div { class: "divider-h", onmousedown: start_resize_bar(resize, bar_h) }

            // bottom: backgrounds library — resizable
            div { class: "bgbar", style: "height:{bar_px}px",
                button { class: "addbg", onclick: move |_| {
                    spawn(async move {
                        let added = import_backgrounds().await;
                        if !added.is_empty() {
                            let mut lib = library.write();
                            for p in added { if !lib.backgrounds.contains(&p) { lib.backgrounds.push(p); } }
                        }
                    });
                }, "+" }
                div { class: bgtile_class(active.is_none()), onclick: on_pick_bg(ui, None), div { class: "bgnone", "None" } }
                for (path, url, is_active) in bg_items.iter().cloned() {
                    div { key: "{path.display()}", class: bgtile_class(is_active), onclick: on_pick_bg(ui, Some(path.clone())),
                        if url.is_empty() { div { class: "bgnone", "…" } } else { img { class: "bgthumb", src: "{url}" } }
                        span { class: "x", onclick: on_remove_bg(ui, path.clone()), "×" }
                    }
                }
            }

            div { class: "status", "{status_msg}" }
        }
    }
}

fn go_set_kind(mut ui: Ui, kind: TransitionKind) {
    ui.xkind.set(kind);
    let dur = if kind == TransitionKind::Cut { 0 } else { ui.xdur.peek().to_owned() };
    send(ui.link, Command::SetTransition { kind, duration_ms: dur });
}

/// The right-hand formatting panel (text is edited inline on the canvas).
#[component]
fn Properties(ui: Ui, b: TextBox) -> Element {
    let align_btn = |a: HAlign, label: &'static str| {
        let on = b.align == a;
        rsx! { button { class: if on { "seg on" } else { "seg" }, onclick: move |_| with_sel_box(ui, move |x| x.align = a), "{label}" } }
    };
    let valign_btn = |a: VAlign, label: &'static str| {
        let on = b.valign == a;
        rsx! { button { class: if on { "seg on" } else { "seg" }, onclick: move |_| with_sel_box(ui, move |x| x.valign = a), "{label}" } }
    };
    let fill_on = b.fill.is_some();
    let fill_color = b.fill.unwrap_or([0.0, 0.0, 0.0, 0.55]);

    rsx! {
        h2 { "Text" }
        div { class: "field", label { "Size" }
            input { r#type: "range", min: "18", max: "180", value: "{b.font_px}", oninput: move |e| { if let Ok(v) = e.value().parse::<f32>() { with_sel_box(ui, move |x| x.font_px = v); } } }
            span { class: "val", "{b.font_px as i32}" }
        }
        div { class: "field", label { "Color" }
            input { r#type: "color", value: "{to_hex(b.color)}", oninput: move |e| { let rgb = hex_rgb(&e.value()); with_sel_box(ui, move |x| { x.color[0]=rgb[0]; x.color[1]=rgb[1]; x.color[2]=rgb[2]; }); } }
            label { class: "check", input { r#type: "checkbox", checked: b.bold, onchange: move |e| { let on = e.checked(); with_sel_box(ui, move |x| x.bold = on); } } "Bold" }
            label { class: "check", input { r#type: "checkbox", checked: b.shadow.is_some(), onchange: move |e| { let on = e.checked(); with_sel_box(ui, move |x| x.shadow = if on { Some(Shadow::default()) } else { None }); } } "Shadow" }
        }
        div { class: "field", label { "Align" }
            div { class: "seg-group", {align_btn(HAlign::Left, "◧")} {align_btn(HAlign::Center, "▣")} {align_btn(HAlign::Right, "◨")} }
            div { class: "seg-group", {valign_btn(VAlign::Top, "⬒")} {valign_btn(VAlign::Center, "▤")} {valign_btn(VAlign::Bottom, "⬓")} }
        }

        h2 { "Box background" }
        div { class: "field",
            label { class: "check", input { r#type: "checkbox", checked: fill_on, onchange: move |e| { let on = e.checked(); with_sel_box(ui, move |x| x.fill = if on { Some([0.0,0.0,0.0,0.55]) } else { None }); } } "Fill" }
            if fill_on { input { r#type: "color", value: "{to_hex(fill_color)}", oninput: move |e| { let rgb = hex_rgb(&e.value()); with_sel_box(ui, move |x| { if let Some(f)=x.fill.as_mut() { f[0]=rgb[0]; f[1]=rgb[1]; f[2]=rgb[2]; } }); } } }
        }
        if fill_on {
            div { class: "field", label { "Opacity" }
                input { r#type: "range", min: "0", max: "100", value: "{(fill_color[3]*100.0) as i32}", oninput: move |e| { if let Ok(v) = e.value().parse::<f32>() { with_sel_box(ui, move |x| { if let Some(f)=x.fill.as_mut() { f[3]=v/100.0; } }); } } }
                span { class: "val", "{(fill_color[3]*100.0) as i32}%" }
            }
            div { class: "field", label { "Corner" }
                input { r#type: "range", min: "0", max: "80", value: "{b.corner_radius}", oninput: move |e| { if let Ok(v) = e.value().parse::<f32>() { with_sel_box(ui, move |x| x.corner_radius = v); } } }
                span { class: "val", "{b.corner_radius as i32}" }
            }
            div { class: "field", label { "Padding" }
                input { r#type: "range", min: "0", max: "120", value: "{b.padding}", oninput: move |e| { if let Ok(v) = e.value().parse::<f32>() { with_sel_box(ui, move |x| x.padding = v); } } }
                span { class: "val", "{b.padding as i32}" }
            }
        }

        h2 { "Presets" }
        div { class: "field",
            button { onclick: move |_| with_sel_box(ui, |x| apply_preset(x, TextBox::lyric(""))), "Lyric" }
            button { onclick: move |_| with_sel_box(ui, |x| apply_preset(x, TextBox::lower_third(""))), "Lower third" }
        }
    }
}
