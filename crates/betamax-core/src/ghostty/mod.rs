//! Terminal engine integration and software raster rendering.
//!
//! Betamax uses qwertty-term, a Rust port of Ghostty's terminal core, as the terminal model and
//! render-state source. It has the libghostty-vt API and is imported under that name. Because it
//! does not yet expose a stable off-screen screenshot renderer, this module currently rasterizes
//! the render state with `cosmic-text` and `swash`. The important contract is that
//! terminal parsing, scrollback, styles, colors, cursor state, title, and working directory come
//! from the engine rather than a JavaScript terminal emulator.
//!
//! # Examples
//!
//! ```
//! use betamax_core::ghostty::{theme_names, PixelSize, TerminalGrid, TerminalTheme};
//!
//! # fn main() -> betamax_core::Result<()> {
//! let names = theme_names()?;
//! assert!(names.iter().any(|name| name == "Aardvark Blue"));
//!
//! let theme = TerminalTheme::from_name("Aardvark Blue")?;
//! assert_eq!(theme.background_hex(), "#102040");
//!
//! let canvas = PixelSize::new(1200, 600);
//! let grid = TerminalGrid::new(80, 24);
//! assert_eq!(canvas.width, 1200);
//! assert_eq!(grid.rows, 24);
//! # Ok(())
//! # }
//! ```

mod clipboard;
pub(crate) mod color;
mod engine;
pub(crate) mod fonts;
mod graphics;
mod inline_image;
mod mouse;
mod prompt;
mod render_hold;
mod renderer;
mod sprites;
mod state;
mod target;
mod theme;
mod title;
mod unsupported;

#[doc(inline)]
pub use engine::{CaptureRequest, GhosttyFrameCapture, GhosttySession, PixelSize, TerminalGrid};
#[doc(inline)]
pub use state::{
    StateCursor, StateRow, StateSpan, StateStyle, StyledSpan, TerminalCell, TerminalState,
};
#[doc(inline)]
pub use theme::{theme_names, TerminalTheme, TextSettings};
#[doc(inline)]
pub use unsupported::{UnsupportedSequence, UnsupportedSequences};
