//! Filesystem-independent layout and display logic. Geometry is in physical pixels.
mod display;
mod guard;
mod icon_pixels;
mod identity;
mod layout;
pub use display::{Monitor, Rect, Topology};
pub use guard::TopologyGuard;
pub use icon_pixels::IconPixels;
pub use layout::{Layouts, MIN_PANEL_DIP, Resolved};
