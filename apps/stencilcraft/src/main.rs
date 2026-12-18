//! Desktop / web binary entrypoint for StencilCraft.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_arch = "wasm32")]
fn main() {
    stencilcraft::run_web();
}

#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
fn main() -> Result<(), String> {
    stencilcraft::run_desktop()
}

#[cfg(target_env = "ohos")]
fn main() -> Result<(), String> {
    Err("StencilCraft on OpenHarmony runs via its embedded library entrypoint".to_string())
}
