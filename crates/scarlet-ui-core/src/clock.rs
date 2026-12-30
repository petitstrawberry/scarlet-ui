//! Monotonic-clock compatibility for native and browser builds.

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub(crate) use std::time::Instant;

#[cfg(all(feature = "std", target_arch = "wasm32"))]
pub(crate) use web_time::Instant;
