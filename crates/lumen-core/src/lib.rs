//! `lumen-core` — shared types with **no GPU and no UI dependencies**.
//!
//! Both binaries depend on this crate:
//! - `lumen-operator` owns a [`Library`], lets the user edit it, and turns the
//!   selected slide into a fully-resolved [`SlidePayload`] that it sends as a
//!   [`Command`] to the projection process.
//! - `lumen-projection` is deliberately *dumb*: it never reads the library file.
//!   It only renders the [`SlidePayload`]s it is told to via [`Command`]s.
//!
//! Keeping the data model and the wire protocol here (and free of `wgpu`/`dioxus`)
//! is what lets the two processes stay decoupled.

pub mod ipc;
pub mod model;
pub mod theme;

pub use ipc::{Command, SlidePayload, TransitionKind};
pub use model::{Library, Rect, Slide, Song, TextBox};
pub use theme::{HAlign, Shadow, VAlign};
