//! Renderable slide content and transition state.
//!
//! A [`SlideContent`] bundles a background source with its text + theme — the
//! complete description of one projected frame. A [`Transition`] holds the
//! *outgoing* slide while the renderer's live slide fades in over it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lumen_core::TextBox;

use crate::background::BackgroundSource;

/// Everything needed to render one slide: a background plus a canvas of text
/// boxes. The background is an `Arc` so it can be shared with the `Gpu`'s
/// path-keyed cache (flipping back to a previously-loaded background is instant).
pub struct SlideContent {
    pub background: Arc<dyn BackgroundSource>,
    pub boxes: Vec<TextBox>,
}

/// How a transition's mix factor is driven.
pub enum Timing {
    /// Animated over real time (the normal crossfade).
    Animated { start: Instant, duration: Duration },
    /// Pinned to a fixed value — used for deterministic snapshot tests.
    Fixed(f32),
}

/// An in-progress crossfade. `prev` is the outgoing slide; the renderer's live
/// slide is the incoming one. A "Cut" is represented by the absence of a
/// `Transition` (the live slide simply changes).
pub struct Transition {
    pub prev: SlideContent,
    pub timing: Timing,
}

impl Transition {
    /// 0.0 = fully showing `prev`; 1.0 = fully showing the live slide.
    pub fn progress(&self) -> f32 {
        match self.timing {
            Timing::Animated { start, duration } => {
                if duration.is_zero() {
                    return 1.0;
                }
                (start.elapsed().as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
            }
            Timing::Fixed(t) => t.clamp(0.0, 1.0),
        }
    }

    /// True once an animated transition has run its course (never for `Fixed`).
    pub fn is_finished(&self) -> bool {
        matches!(self.timing, Timing::Animated { .. }) && self.progress() >= 1.0
    }

    pub fn is_animating(&self) -> bool {
        matches!(self.timing, Timing::Animated { .. }) && self.progress() < 1.0
    }
}
