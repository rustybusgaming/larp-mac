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
//! public way to move it. Two ways round that ([`GsMode`]):
//!
//! * [`GsMode::Fixed`], the default: `gs` never moves. macOS leaves two
//!   words of its thread data unused for Windows code, exactly
//!   `gs:[0x30]` and `gs:[0x58]`; they get the TEB and its TLS array.
//!   Crossings are plain calls.
//! * [`GsMode::Swap`] (`LARP_GS=swap`): the base is swapped at every
//!   crossing, as Wine has done since 2025 (with the private
//!   `_thread_set_tsd_base`): to the TEB on the way into title code, back
//!   to the system's on the way out and whenever the title calls one of
//!   our functions. Exact, but each swap is a system call, about 6 µs
//!   under Rosetta 2.
//!
//! Linux leaves `gs` to programs: there it is the TEB, for good or between
//! swaps, and the tests run both modes.
//!
//! [`ImportResolver`]: crate::ImportResolver

mod bind;
mod code;
mod map;
mod thread;

pub use bind::{BindReport, MissingImport};
pub use map::{Image, MapError, Placement, map};
pub use thread::{
    GsMode, MAX_ARGS, Teb, ThreadError, call, call_f64, current_teb, gs_mode, host_function, teb,
};
