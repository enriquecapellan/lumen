//! Styling primitives shared by the data model and the renderer.
//!
//! Colors are straight RGBA in `[0.0, 1.0]` (written as-is into an sRGB target).
//! Lengths inside a [`crate::TextBox`] are in *design pixels* on a 1920×1080
//! canvas; the renderer scales them to the real output resolution so a slide
//! looks the same on any projector.

use serde::{Deserialize, Serialize};

/// Horizontal alignment of text lines within a text box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

/// Vertical placement of the text block within its box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VAlign {
    Top,
    Center,
    Bottom,
}

/// A drop shadow drawn by rendering the text a second time, offset and dark,
/// *behind* the main text. Cheap, and dramatically improves legibility over
/// photographic backgrounds (glyphon has no native outline).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    /// Offset in design pixels, applied right/down.
    pub offset: [f32; 2],
    pub color: [f32; 4],
}

impl Default for Shadow {
    fn default() -> Self {
        Shadow {
            offset: [3.0, 4.0],
            color: [0.0, 0.0, 0.0, 0.85],
        }
    }
}
