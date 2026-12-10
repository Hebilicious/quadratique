#![forbid(unsafe_code)]

pub mod engine;
pub mod sql;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
#[cfg(target_arch = "wasm32")]
pub mod wasm;
pub mod ws;
