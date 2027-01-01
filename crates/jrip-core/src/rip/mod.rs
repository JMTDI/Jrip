//! Ripping with verification.

mod crc;
mod engine;
pub mod verify;

pub use engine::{
    RipEvent, RipMode, RipOptions, RipOutput, RipReport, RipStage, TrackOutput, TrackReport,
    TrackStatus, rip,
};
