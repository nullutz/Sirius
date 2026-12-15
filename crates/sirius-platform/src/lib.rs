//! Platform-specific desktop adapters for Sirius.
mod clock;
mod host;
mod sampling;

pub use clock::{FrameClock, FrameStats};
pub use host::{Host, desktop_available, probe_host};
pub use sampling::{candidates, fallback, sample};
