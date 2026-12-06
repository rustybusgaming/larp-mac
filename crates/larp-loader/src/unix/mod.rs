//! The loader for macOS without Wine (and Linux, where its tests run).
//!
//! On Windows, and under Wine, the system's loader maps the title
//! ([`crate::load`]). Here nothing knows a PE image, so this module does the
//! loader's work itself:
//!
//! 1. [`map()`] the image: reserve its size (at its preferred base when that
//!    is free), copy its headers and sections, apply its base relocations and
//!    give it a static TLS slot;
//! 2. [`Image::bind`] every import through an [`ImportResolver`]: a function
//!    of ours is reached through the gs thunk (below), another image's
//!    export directly, anything nobody provides through a stub that reports
//!    the call ([`MissingImport`]);
//! 3. [`Image::protect`] its sections as their flags ask;
//! 4. [`Image::attach`] it (TLS callbacks, then `DllMain`), and call any of
//!    its functions with [`call`]: on the calling thread, with a Windows
//!    thread block (TEB) of that thread's own at `gs`.
//!
//! Windows x64 code finds its thread block through `gs`: `gs:[0x30]` is the
//! block itself, `gs:[0x58]` its TLS array, `gs:[0x10]` the stack limit
//! `__chkstk` reads. macOS keeps its own thread data at `gs`, and gives no
//! public way to move it, so the base is swapped at every crossing, as Wine
//! has done since 2025 (with the private `_thread_set_tsd_base`): to the TEB on
//! the way into title code, back to the system's on the way out and
//! whenever the title calls one of our functions. Linux leaves `gs` to
//! programs; the same swaps run there, so the tests exercise the code macOS
//! runs.
//!
//! [`ImportResolver`]: crate::ImportResolver

mod bind;
mod code;
mod map;
mod thread;

pub use bind::{BindReport, MissingImport};
pub use map::{Image, MapError, Placement, map};
pub use thread::{MAX_ARGS, Teb, ThreadError, call, call_f64, current_teb, host_function, teb};
