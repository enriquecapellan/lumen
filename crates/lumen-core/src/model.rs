//! The song library data model and its JSON persistence.
//!
//! A slide is a **canvas of text boxes** (`Vec<TextBox>`) over an optional
//! background image — the ProPresenter-style element model. Older libraries that
//! stored a slide as plain `lines` are migrated on load (see [`Slide::migrate`]).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::ipc::SlidePayload;
use crate::theme::{HAlign, Shadow, VAlign};

/// A rectangle in normalized coordinates: `x`/`y`/`w`/`h` are fractions of the
/// 1920×1080 design canvas, so a layout is resolution-independent.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }

    /// Keep the box on-canvas with a sane minimum size — handy after a drag.
    pub fn clamped(self) -> Rect {
        let w = self.w.clamp(0.05, 1.0);
        let h = self.h.clamp(0.04, 1.0);
        Rect {
            w,
            h,
            x: self.x.clamp(0.0, 1.0 - w),
            y: self.y.clamp(0.0, 1.0 - h),
        }
    }
}

/// One positioned, styled text box — the only slide element type in v1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextBox {
    pub rect: Rect,
    pub text: String,
    /// Font size in design pixels (on the 1920×1080 canvas).
    pub font_px: f32,
    pub line_height: f32,
    pub color: [f32; 4],
    pub align: HAlign,
    pub valign: VAlign,
    pub bold: bool,
    /// Background fill behind the text (rgba); `None` = transparent.
    pub fill: Option<[f32; 4]>,
    /// Text inset from the box edges, design pixels.
    pub padding: f32,
    /// Rounded-corner radius for the fill, design pixels.
    pub corner_radius: f32,
    pub shadow: Option<Shadow>,
}

impl TextBox {
    /// Centered white lyric text with a soft shadow and no fill — the default.
    pub fn lyric(text: impl Into<String>) -> Self {
        TextBox {
            rect: Rect::new(0.08, 0.58, 0.84, 0.36),
            text: text.into(),
            font_px: 84.0,
            line_height: 1.2,
            color: [1.0, 1.0, 1.0, 1.0],
            align: HAlign::Center,
            valign: VAlign::Center,
            bold: true,
            fill: None,
            padding: 28.0,
            corner_radius: 0.0,
            shadow: Some(Shadow::default()),
        }
    }

    /// A full-width lower-third band with a translucent dark fill.
    pub fn lower_third(text: impl Into<String>) -> Self {
        TextBox {
            rect: Rect::new(0.0, 0.74, 1.0, 0.22),
            text: text.into(),
            font_px: 70.0,
            line_height: 1.15,
            color: [1.0, 1.0, 1.0, 1.0],
            align: HAlign::Center,
            valign: VAlign::Center,
            bold: true,
            fill: Some([0.0, 0.0, 0.0, 0.55]),
            padding: 24.0,
            corner_radius: 0.0,
            shadow: Some(Shadow::default()),
        }
    }

    /// A small box for the editor's "add text box" action.
    pub fn new_default() -> Self {
        TextBox {
            rect: Rect::new(0.3, 0.4, 0.4, 0.2),
            text: "New text".to_string(),
            font_px: 64.0,
            corner_radius: 16.0,
            ..TextBox::lyric("New text")
        }
    }
}

impl Default for TextBox {
    fn default() -> Self {
        TextBox::lyric("")
    }
}

/// One projected slide: a canvas of text boxes over an optional background.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Slide {
    #[serde(default)]
    pub boxes: Vec<TextBox>,
    /// Legacy per-slide background. The current model uses a single global
    /// [`Library::active_background`]; any value here is folded into the library's
    /// background list on load and never re-serialized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<PathBuf>,
    /// Legacy pre-canvas field; migrated into `boxes` on load, never re-serialized.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<String>,
}

impl Slide {
    /// Build a slide with a single centered lyric box (used by the seed data).
    pub fn lyric(lines: &[&str]) -> Self {
        Slide {
            boxes: vec![TextBox::lyric(lines.join("\n"))],
            background: None,
            lines: Vec::new(),
        }
    }

    /// Convert any legacy `lines` into a lyric text box. Idempotent.
    fn migrate(&mut self) {
        if self.boxes.is_empty() && !self.lines.is_empty() {
            self.boxes.push(TextBox::lyric(self.lines.join("\n")));
        }
        self.lines.clear();
    }
}

/// A song: a title and an ordered list of slides.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Song {
    pub title: String,
    pub slides: Vec<Slide>,
}

/// The whole library: songs, the background media library, and the single
/// background currently shown live.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Library {
    pub songs: Vec<Song>,
    /// Background media library. Files live in a `backgrounds/` folder next to
    /// the library JSON.
    #[serde(default)]
    pub backgrounds: Vec<PathBuf>,
    /// The background currently shown live (a path also present in `backgrounds`).
    #[serde(default)]
    pub active_background: Option<PathBuf>,
    /// Legacy global default background; folded into `backgrounds` on load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_background: Option<PathBuf>,
}

impl Library {
    /// Load from a JSON file (migrating any legacy fields), or return the bundled
    /// seed library if the file does not exist yet.
    pub fn load_or_seed(path: impl AsRef<Path>) -> Result<Library> {
        let path = path.as_ref();
        if path.exists() {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("reading library {}", path.display()))?;
            let mut lib: Library = serde_json::from_str(&text)
                .with_context(|| format!("parsing library {}", path.display()))?;
            lib.migrate();
            Ok(lib)
        } else {
            Ok(Library::seed())
        }
    }

    /// Fold legacy per-slide / default backgrounds into the media library and the
    /// active background, and migrate legacy slide `lines` into text boxes.
    fn migrate(&mut self) {
        let mut bgs = std::mem::take(&mut self.backgrounds);
        let add = |bgs: &mut Vec<PathBuf>, p: PathBuf| {
            if !bgs.contains(&p) {
                bgs.push(p);
            }
        };
        if let Some(def) = self.default_background.take() {
            if self.active_background.is_none() {
                self.active_background = Some(def.clone());
            }
            add(&mut bgs, def);
        }
        for song in &mut self.songs {
            for slide in &mut song.slides {
                slide.migrate();
                if let Some(bg) = slide.background.take() {
                    add(&mut bgs, bg);
                }
            }
        }
        self.backgrounds = bgs;
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(path, text).with_context(|| format!("writing library {}", path.display()))
    }

    /// Build the [`SlidePayload`] for (song, slide): the active background layer
    /// plus the slide's text boxes.
    pub fn payload(&self, song_idx: usize, slide_idx: usize) -> Option<SlidePayload> {
        let song = self.songs.get(song_idx)?;
        let slide = song.slides.get(slide_idx)?;
        Some(SlidePayload {
            key: format!("{song_idx}:{slide_idx}"),
            background: self.active_background.clone(),
            boxes: slide.boxes.clone(),
        })
    }

    /// Five public-domain hymns so the app has content to present on first run.
    pub fn seed() -> Library {
        let song = |title: &str, slides: Vec<Slide>| Song {
            title: title.to_string(),
            slides,
        };

        Library {
            // Sample images so the backgrounds strip isn't empty on first run.
            backgrounds: vec![
                PathBuf::from("assets/backgrounds/mountains.jpg"),
                PathBuf::from("assets/backgrounds/worship.jpg"),
            ],
            active_background: None,
            default_background: None,
            songs: vec![
                song(
                    "Amazing Grace",
                    vec![
                        Slide::lyric(&[
                            "Amazing grace! how sweet the sound,",
                            "That saved a wretch like me!",
                            "I once was lost, but now am found,",
                            "Was blind, but now I see.",
                        ]),
                        Slide::lyric(&[
                            "'Twas grace that taught my heart to fear,",
                            "And grace my fears relieved;",
                            "How precious did that grace appear",
                            "The hour I first believed!",
                        ]),
                        Slide::lyric(&[
                            "Through many dangers, toils and snares,",
                            "I have already come;",
                            "'Tis grace hath brought me safe thus far,",
                            "And grace will lead me home.",
                        ]),
                    ],
                ),
                song(
                    "Holy, Holy, Holy",
                    vec![
                        Slide::lyric(&[
                            "Holy, holy, holy! Lord God Almighty!",
                            "Early in the morning our song shall rise to Thee;",
                            "Holy, holy, holy! merciful and mighty!",
                            "God in three Persons, blessed Trinity!",
                        ]),
                        Slide::lyric(&[
                            "Holy, holy, holy! all the saints adore Thee,",
                            "Casting down their golden crowns around the glassy sea;",
                            "Cherubim and seraphim falling down before Thee,",
                            "Which wert, and art, and evermore shalt be.",
                        ]),
                    ],
                ),
                song(
                    "Be Thou My Vision",
                    vec![
                        Slide::lyric(&[
                            "Be Thou my Vision, O Lord of my heart;",
                            "Naught be all else to me, save that Thou art;",
                            "Thou my best thought, by day or by night,",
                            "Waking or sleeping, Thy presence my light.",
                        ]),
                        Slide::lyric(&[
                            "Be Thou my Wisdom, and Thou my true Word;",
                            "I ever with Thee and Thou with me, Lord;",
                            "Thou my great Father, I Thy true son;",
                            "Thou in me dwelling, and I with Thee one.",
                        ]),
                    ],
                ),
                song(
                    "It Is Well with My Soul",
                    vec![
                        Slide::lyric(&[
                            "When peace, like a river, attendeth my way,",
                            "When sorrows like sea billows roll;",
                            "Whatever my lot, Thou hast taught me to say,",
                            "It is well, it is well, with my soul.",
                        ]),
                        Slide::lyric(&[
                            "It is well (it is well)",
                            "With my soul (with my soul)",
                            "It is well, it is well, with my soul.",
                        ]),
                    ],
                ),
                song(
                    "Crown Him with Many Crowns",
                    vec![
                        Slide::lyric(&[
                            "Crown Him with many crowns,",
                            "The Lamb upon His throne;",
                            "Hark! how the heavenly anthem drowns",
                            "All music but its own!",
                        ]),
                        Slide::lyric(&[
                            "Awake, my soul, and sing",
                            "Of Him who died for thee,",
                            "And hail Him as thy matchless King",
                            "Through all eternity.",
                        ]),
                    ],
                ),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_round_trips_through_json() {
        let lib = Library::seed();
        let json = serde_json::to_string_pretty(&lib).unwrap();
        let back: Library = serde_json::from_str(&json).unwrap();
        assert_eq!(lib, back, "library should survive a JSON round-trip");
        assert_eq!(back.songs.len(), 5);
    }

    #[test]
    fn payload_uses_active_background() {
        let mut lib = Library::seed();
        let p = lib.payload(0, 0).expect("first slide resolves");
        assert_eq!(p.boxes.len(), 1);
        assert!(p.boxes[0].text.contains("Amazing grace"));
        assert_eq!(p.key, "0:0");
        assert!(p.background.is_none(), "no active background by default");

        lib.active_background = Some(PathBuf::from("backgrounds/x.jpg"));
        let p = lib.payload(0, 0).unwrap();
        assert_eq!(p.background, Some(PathBuf::from("backgrounds/x.jpg")));
        assert!(lib.payload(99, 0).is_none(), "out-of-range -> None");
    }

    #[test]
    fn migrate_folds_legacy_backgrounds_and_lines() {
        // A library written by the pre-redesign model: a global default
        // background plus a slide with a per-slide background and legacy lines.
        let legacy = r#"{
            "songs": [{
                "title": "Old Song",
                "slides": [{ "lines": ["line one", "line two"], "background": "old/bg.jpg" }]
            }],
            "default_background": "old/default.jpg"
        }"#;
        let lib: Library = {
            let mut l: Library = serde_json::from_str(legacy).unwrap();
            l.migrate();
            l
        };
        // Legacy lines -> a text box.
        let slide = &lib.songs[0].slides[0];
        assert!(slide.lines.is_empty());
        assert!(slide.background.is_none(), "per-slide bg folded away");
        assert_eq!(slide.boxes[0].text, "line one\nline two");
        // Both legacy backgrounds folded into the media library.
        assert!(lib.backgrounds.contains(&PathBuf::from("old/default.jpg")));
        assert!(lib.backgrounds.contains(&PathBuf::from("old/bg.jpg")));
        // The old default becomes the active background.
        assert_eq!(lib.active_background, Some(PathBuf::from("old/default.jpg")));
    }
}
