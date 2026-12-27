//! Dolphin runtime validation for GFZE01 images.
//!
//! Pure pieces (MEM1 location, main.rel section resolution, COLI comparison)
//! are separated from the process driver so they can be tested without
//! Dolphin.

pub mod checks;
pub mod guest;
pub mod launch;
pub mod process;
pub mod run;
pub mod smoke;
pub mod telemetry;

pub use guest::{GuestMemory, MainRelSections};

#[derive(Debug, thiserror::Error)]
pub enum TestError {
    #[error("guest address {addr:#010x}+{len:#x} is outside MEM1")]
    OutOfRange { addr: u32, len: usize },
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Runtime(String),
}

pub type Result<T> = std::result::Result<T, TestError>;
