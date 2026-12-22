//! Backend-independent SGFX encoder for ScarletUI paint commands.
//!
//! The renderer tessellates ScarletUI's backend-neutral paint list directly
//! into SGFX IR. SGFX backend sessions retain ownership of physical images,
//! resource caches, queues, and presentation.

#![cfg_attr(not(feature = "std"), no_std)]

#[cfg(all(feature = "std", feature = "legacy-scarlet-std"))]
compile_error!("`std` and `legacy-scarlet-std` are mutually exclusive");

#[cfg(not(any(feature = "std", feature = "legacy-scarlet-std")))]
compile_error!("either `std` or `legacy-scarlet-std` must be enabled");

extern crate alloc;

mod canvas;
mod error;
mod external_surface;
mod geometry;
mod lowering;
mod submission;
mod upload;
mod scaled_buffer;

pub use canvas::{
    SgfxCanvas, SgfxCanvasDraw, SgfxCanvasFrame, SgfxCanvasHandle, SgfxCanvasRenderObject,
    SgfxCanvasVertex, SgfxMesh, SgfxMeshHandle, SgfxTexture, SgfxTextureHandle,
};
pub use error::{Error, FrameError, Result, Stage};
pub use external_surface::{ExternalGpuSurface, ExternalGpuSurfaceRenderObject, SgfxFrameLease};
pub use lowering::SgfxExternalTextureBinding;
pub use lowering::SgfxPaintEncoder;
pub use lowering::external_frame_leases;
pub use submission::{FrameExecutor, FrameSubmissionError};
pub use upload::upload_texture;
pub use scaled_buffer::paint_scaled_buffer;
