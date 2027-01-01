//! ScarletUI facade crate.
//!
//! UI implementation lives in `scarlet-ui-core`; platform backends live in
//! separate backend crates. This crate preserves the app-facing `scarlet_ui`
//! API and selects the requested backend at the target-specific composition
//! root.
//!
//! # Documentation
//!
//! Start with the [Getting started guide](https://ui.scarlet-os.org/getting-started/)
//! for application setup and the [guides](https://ui.scarlet-os.org/reference/project/)
//! for usage and architecture. This reference describes the Rust API.
//!
//! The website's API reference is built with `std`, `platform-winit` and `preview`.
//! Web and Scarlet backend items are target-specific and are not included in that
//! native build. Platform features are mutually exclusive; do not use
//! `--all-features` to build this crate's documentation.
//!
//! Dependency direction:
//!
//! ```text
//! scarlet-ui-platform-sws  ----.
//!                              v
//! apps --> scarlet-ui ---> scarlet-ui-core
//!                              ^
//! scarlet-ui-platform-winit ---'
//! ```

extern crate alloc;

#[cfg(all(feature = "platform-sws", feature = "platform-winit"))]
compile_error!(
    "scarlet-ui platform features `platform-sws` and `platform-winit` are mutually exclusive"
);

#[cfg(all(feature = "platform-sws", not(target_os = "scarlet")))]
compile_error!("scarlet-ui feature `platform-sws` requires target_os = \"scarlet\"");

#[cfg(all(feature = "platform-winit", target_os = "scarlet"))]
compile_error!("scarlet-ui feature `platform-winit` is unavailable on target_os = \"scarlet\"");

#[cfg(all(feature = "platform-web", not(target_arch = "wasm32")))]
compile_error!("scarlet-ui feature `platform-web` requires target_arch = \"wasm32\"");

#[cfg(all(
    feature = "platform-web",
    any(feature = "platform-sws", feature = "platform-winit")
))]
compile_error!("scarlet-ui platform features are mutually exclusive");

pub use scarlet_ui_core::*;

#[cfg(all(feature = "platform-web", target_arch = "wasm32"))]
pub use scarlet_ui_platform_web::{
    ExternalGpuSurface, SafeAreaMode, SgfxCanvas, SgfxCanvasDraw,
    SgfxCanvasFrame, SgfxCanvasHandle, SgfxCanvasVertex, SgfxFrameLease,
    SgfxMesh, SgfxMeshHandle, SgfxTexture, SgfxTextureHandle, WebApp, WebOptions,
    browser_safe_area_insets, run as run_web, run_with_options as run_web_with_options,
};
#[cfg(all(feature = "platform-web", target_arch = "wasm32"))]
#[doc(hidden)]
pub use scarlet_ui_platform_web::{ExternalGpuSurfaceRenderObject, SgfxCanvasRenderObject};

#[cfg(all(feature = "platform-sws", target_os = "scarlet"))]
pub use scarlet_ui_platform_sws::{
    ChromaLocation, ExternalGpuSurface, SWSPlatformWindow,
    SgfxCanvas, SgfxCanvasDraw, SgfxCanvasFrame, SgfxCanvasHandle,
    SgfxCanvasVertex, SgfxFrameLease, SgfxMesh, SgfxMeshHandle, SgfxTexture, SgfxTextureHandle,
    SharedImageError, SwsBackend, YcbcrConversion, YcbcrMatrix, YcbcrRange, shared_bgra8_texture,
    shared_bgra8_texture_from_raw, shared_nv12_texture,
};
#[cfg(all(feature = "platform-sws", target_os = "scarlet"))]
#[doc(hidden)]
pub use scarlet_ui_platform_sws::{ExternalGpuSurfaceRenderObject, SgfxCanvasRenderObject};
#[cfg(all(feature = "platform-winit", not(target_os = "scarlet")))]
pub use scarlet_ui_platform_winit::{
    ExternalGpuSurface, SgfxCanvas, SgfxCanvasDraw,
    SgfxCanvasFrame, SgfxCanvasHandle, SgfxCanvasVertex, SgfxFrameLease,
    SgfxMesh, SgfxMeshHandle, SgfxTexture, SgfxTextureHandle, WinitBackend, WinitPlatformWindow,
};
#[cfg(all(feature = "platform-winit", not(target_os = "scarlet")))]
#[doc(hidden)]
pub use scarlet_ui_platform_winit::{ExternalGpuSurfaceRenderObject, SgfxCanvasRenderObject};

/// Extension methods for running applications with the selected backend.
pub trait ApplicationRunExt: Application {
    /// Run with the platform backend selected by this crate's features.
    ///
    /// # Returns
    ///
    /// `Ok(())` when the application exits normally.
    #[cfg(any(
        all(feature = "platform-sws", target_os = "scarlet"),
        all(feature = "platform-winit", not(target_os = "scarlet"))
    ))]
    fn run(&mut self) -> Result<()>
    where
        Self: Sized,
    {
        selected_platform::run(self)
    }
}

impl<T: Application> ApplicationRunExt for T {}

#[cfg(any(
    all(feature = "platform-sws", target_os = "scarlet"),
    all(feature = "platform-winit", not(target_os = "scarlet"))
))]
mod selected_platform {
    use alloc::boxed::Box;

    use scarlet_ui_core::{Application, ApplicationRunner, Result};

    pub(super) fn run<A>(app: &mut A) -> Result<()>
    where
        A: Application,
    {
        ApplicationRunner::new(selected_backend()).run(app)
    }

    #[cfg(all(feature = "platform-sws", target_os = "scarlet"))]
    fn selected_backend() -> Box<dyn scarlet_ui_core::PlatformBackend> {
        Box::new(scarlet_ui_platform_sws::SwsBackend::new())
    }

    #[cfg(all(feature = "platform-winit", not(target_os = "scarlet")))]
    fn selected_backend() -> Box<dyn scarlet_ui_core::PlatformBackend> {
        Box::new(scarlet_ui_platform_winit::WinitBackend::new())
    }
}

/// Prelude module for convenient imports.
pub mod prelude {
    pub use scarlet_ui_core::prelude::*;

    pub use crate::ApplicationRunExt;
    // The derives name this crate, so the prelude of the core lacks them.
    pub use scarlet_ui_macros::{ApplicationState, View};
    #[cfg(all(feature = "platform-winit", not(target_os = "scarlet")))]
    pub use crate::{
        ExternalGpuSurface, SgfxCanvas, SgfxCanvasDraw, SgfxCanvasFrame, SgfxCanvasHandle,
        SgfxCanvasVertex, SgfxMesh, SgfxMeshHandle, SgfxTexture, SgfxTextureHandle,
    };
    #[cfg(all(feature = "platform-web", target_arch = "wasm32"))]
    pub use crate::{
        ExternalGpuSurface, SgfxCanvas, SgfxCanvasDraw, SgfxCanvasFrame, SgfxCanvasHandle,
        SgfxCanvasVertex, SgfxMesh, SgfxMeshHandle, SgfxTexture, SgfxTextureHandle,
    };
    #[cfg(all(feature = "platform-sws", target_os = "scarlet"))]
    pub use crate::{
        ExternalGpuSurface, SgfxCanvas, SgfxCanvasDraw, SgfxCanvasFrame, SgfxCanvasHandle,
        SgfxCanvasVertex, SgfxMesh, SgfxMeshHandle, SgfxTexture, SgfxTextureHandle,
        SharedImageError, shared_bgra8_texture, shared_bgra8_texture_from_raw,
    };
}
