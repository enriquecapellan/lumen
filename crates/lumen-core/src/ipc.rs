//! The wire protocol between operator (parent process) and projection (child).
//!
//! Transport is intentionally boring: the operator spawns the projection binary
//! with its stdin piped, and writes one JSON-encoded [`Command`] per line. The
//! projection reads lines off stdin on a background thread. No sockets, no ports.
//!
//! Commands carry **fully-resolved payloads**, never library IDs — the
//! projection process knows nothing about songs or files-on-disk beyond the
//! image path it is handed. This keeps it a pure renderer.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::TextBox;

/// One slide, resolved to exactly what the renderer needs: a background plus the
/// canvas of text boxes to draw over it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlidePayload {
    /// Stable key so the renderer can tell whether a `Show` matches the slide it
    /// already `Preload`ed (and skip re-decoding the background).
    pub key: String,
    /// Absolute path to a background image, or `None` for the built-in gradient.
    pub background: Option<PathBuf>,
    pub boxes: Vec<TextBox>,
}

impl SlidePayload {
    /// A blank slide (no text) over the gradient background.
    pub fn blank(key: impl Into<String>) -> Self {
        SlidePayload {
            key: key.into(),
            background: None,
            boxes: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionKind {
    /// Instant swap.
    Cut,
    /// Animated cross-dissolve over the configured duration.
    Crossfade,
}

/// Messages the operator sends to the projection renderer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    /// Prepare a slide's GPU resources without showing it, so a later `Show`
    /// with the same `key` is instant.
    Preload(SlidePayload),
    /// Make a slide live, using the current transition.
    Show(SlidePayload),
    /// Set the transition used by subsequent `Show`s.
    SetTransition { kind: TransitionKind, duration_ms: u32 },
    /// Fade to black (keeps the slide loaded; the next `Show` brings it back).
    Blank,
    /// Remove text but keep the background visible.
    Clear,
    /// Move the projection window to monitor `index` (from the enumerated list),
    /// borderless-fullscreen. Out-of-range falls back to windowed.
    SetProjectionMonitor(usize),
    /// Show or hide the projection window (e.g. while setting up before a service).
    SetProjectionVisible(bool),
    /// Liveness check; the projection logs a pong. Useful for the handshake.
    Ping,
    /// Ask the projection to exit cleanly.
    Quit,
}

impl Command {
    /// Serialize as one JSON line (including the trailing newline) and flush.
    pub fn write_line<W: Write>(&self, w: &mut W) -> io::Result<()> {
        let json = serde_json::to_string(self).map_err(io::Error::other)?;
        w.write_all(json.as_bytes())?;
        w.write_all(b"\n")?;
        w.flush()
    }

    /// Read newline-delimited commands from `reader`, yielding each decoded
    /// [`Command`]. Malformed lines are skipped (logged by the caller). The
    /// iterator ends when the stream closes (operator exited).
    pub fn read_lines<R: BufRead>(reader: R) -> impl Iterator<Item = io::Result<Command>> {
        reader.lines().filter_map(|line| match line {
            Ok(l) if l.trim().is_empty() => None,
            Ok(l) => Some(serde_json::from_str(&l).map_err(io::Error::other)),
            Err(e) => Some(Err(e)),
        })
    }
}
