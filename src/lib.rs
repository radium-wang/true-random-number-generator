#![forbid(unsafe_code)]
pub type Result<T> = std::result::Result<T, String>;
pub mod config;
pub mod direct;
pub mod distribution;
pub mod health;
pub mod local;
pub mod physical;
#[cfg(feature = "remote")]
mod quantum;
pub mod record;
pub mod stream;

pub mod batch;
pub mod source;
pub mod study;
