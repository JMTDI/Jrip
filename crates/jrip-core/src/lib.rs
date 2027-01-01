//! Jrip's core: disc access, ripping, metadata, encoding and tagging, without any UI.

pub mod audiobook;
pub mod disc;
pub mod encode;
pub mod error;
pub mod job;
pub mod library;
pub mod metadata;
pub mod model;
pub mod notify;
pub mod retag;
pub mod rip;
pub mod settings;
pub mod store;
pub mod tag;

pub use error::{Error, Result};
