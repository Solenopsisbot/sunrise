//! Cargo's rustc wrapper for the registry route, built as the fixture's adapter executable.
//!
//! `stage_and_cargo` runs the tool that compiles the mods as `RUSTC_WRAPPER`; the tool dispatches to
//! [`sunrise_native_build::registry_rustc::wrapper`] on that path. This example is the same
//! entry point as a standalone program, so the registry fixture exercises the real adapter.
fn main() {
    std::process::exit(sunrise_native_build::registry_rustc::wrapper().unwrap_or(0));
}
