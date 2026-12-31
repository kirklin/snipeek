//! Everything Snipeek does with pixels that needs no window and no operating system.

pub mod annotation;
pub mod backdrop;
mod bitmap;
pub mod blocks;
pub mod card;
pub mod color;
pub mod cover;
pub mod diff;
mod geometry;
pub mod glow;
pub mod labels;
pub mod layout;
pub mod measure;
pub mod ocr;
pub mod render;
pub mod sensitive;
pub mod snap;
pub mod stitch;
pub mod text;

pub use bitmap::Bitmap;
pub use geometry::{Point, Rect};
