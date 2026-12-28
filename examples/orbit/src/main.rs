//! Native entry point. The browser starts in `lib.rs`.
#[cfg(not(target_arch = "wasm32"))]
mod catalog;
#[cfg(not(target_arch = "wasm32"))]
mod compare;
#[cfg(all(test, not(target_arch = "wasm32"), not(target_os = "scarlet")))]
mod film;
#[cfg(not(target_arch = "wasm32"))]
mod math;
#[cfg(not(target_arch = "wasm32"))]
mod model;
#[cfg(not(target_arch = "wasm32"))]
mod scene;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
#[cfg(not(target_arch = "wasm32"))]
mod textures;
#[cfg(target_os = "macos")]
mod title_bar;
#[cfg(not(target_arch = "wasm32"))]
mod ui;
#[cfg(not(target_arch = "wasm32"))]
mod widgets;
#[cfg(not(target_arch = "wasm32"))]
mod world;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> scarlet_ui::Result<()> {
    use scarlet_ui::prelude::*;
    ui::Orbit::new().run()
}
#[cfg(target_arch = "wasm32")]
fn main() {}
