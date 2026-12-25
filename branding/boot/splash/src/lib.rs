//! The boot screen of eyahOS: `raster` fills outlines, `scene` moves the parts of the picture, `sys` talks to the kernel.
pub mod raster;
pub mod scene;
#[rustfmt::skip]
pub mod shapes;
pub mod sys;
