//! Hand-written bindings to the part of the WinFsp 2.1 C API Amarre needs,
//! with `winfsp-x64.dll` loaded at run time (no import library).
#![cfg(windows)]

#[cfg(not(target_arch = "x86_64"))]
compile_error!("winfsp-ffi only supports x86_64 Windows");

mod load;
pub mod sys;

pub use load::{Api, LoadError, api, load_from};
