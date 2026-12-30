//! Byte-level readers and writers for F-Zero GX (GFZE01) files.

pub mod bin;
pub mod coli;
pub mod coli_layout;
pub mod coli_relocation;
pub mod collision;
pub mod disc;
pub mod disc_layout;
pub mod disc_rebuild;
pub mod disc_writer;
pub mod error;
pub mod gcmf;
pub mod glb;
pub mod gma;
pub mod gx_tpl;
pub mod line;
pub mod lz;
pub mod minimap;
pub mod stage_tpl;
pub mod texture;
pub mod tpl;
pub mod track_segment;

pub use error::{Error, Result};
