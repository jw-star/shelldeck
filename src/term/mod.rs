//! The terminal: emulation, key and mouse encoding, and the GPUI view.

pub mod commands;
pub mod frame;
pub mod keys;
pub mod model;
pub mod mouse;
pub mod palette;
pub mod search;
pub mod view;

pub use view::{TerminalEvent, TerminalView};
