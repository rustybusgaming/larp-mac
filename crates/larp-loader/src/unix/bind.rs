//! Binding an image's imports: every slot of its import address tables
//! (the delay-loaded ones too, at once) gets the address the resolver
//! gives, through the gs thunk if it is a function of ours.

use std::sync::atomic::{AtomicU64, Ordering};

use larp_pe::ImportModule;

use super::code;
use super::map::{Image, MapError};
use super::thread::{GsMode, gs_mode, host_thunk};
use crate::{ImportResolver, Provenance, Resolution};

/// An import nobody provides, and how often the title has called it. Its
/// stub returns 0.
#[derive(Debug)]
pub struct MissingImport {
    pub dll: String,
    pub symbol: String,
    calls: AtomicU64,
}

impl MissingImport {
    /// How many times the title has called it.
    pub fn calls(&self) -> u64 {
        self.calls.load(Ordering::Relaxed)
    }
}

/// What [`Image::bind`] did.
#[derive(Debug, Default)]
pub struct BindReport {
    /// Slots given a function of ours (`Provenance::Hle` or `Host`):
    /// directly, or in [`GsMode::Swap`] behind the gs thunk.
    pub ours: usize,
    /// Slots given another image's export, directly.
    pub title: usize,
    /// Imports nobody provides, each behind a reporting stub.
    pub missing: Vec<&'static MissingImport>,
}

/// One stub per slot that needs one, this many bytes apart.
const STUB: usize = 48;

/// Called by a missing import's stub, through the gs thunk.
extern "win64" fn missing_called(import: &MissingImport) -> u64 {
    if import.calls.fetch_add(1, Ordering::Relaxed) == 0 {
        tracing::warn!(dll = %import.dll, symbol = %import.symbol, "the title called an import nobody provides; it returns 0");
    }
    0
}

impl Image {
    /// Fills every import slot, the delay-loaded imports' too, with what
    /// `resolver` gives. A function of ours (`Provenance::Hle` or `Host`)
    /// is called directly, or in [`GsMode::Swap`] through a stub that
    /// enters the gs thunk (`gs` on the system's while it runs); another
    /// image's export directly; anything unresolved through a stub that
    /// counts the call, logs it once and returns 0.
    pub fn bind(&self, resolver: &dyn ImportResolver) -> Result<BindReport, MapError> {
        let mut report = BindReport::default();
        let mut stubs = Vec::new();
        // (slot RVA, address, or offset of its stub in `stubs`)
        let mut slots: Vec<(u32, Slot)> = Vec::new();
        let swap = gs_mode() == GsMode::Swap;
        let thunk = host_thunk as *const () as u64;
        let modules: Vec<&ImportModule> = self
            .info()
            .imports
            .iter()
            .chain(&self.info().delay_imports)
            .collect();
        for module in modules {
            for entry in &module.entries {
                let slot = match resolver.resolve(&module.dll, &entry.symbol) {
                    Resolution::Found {
                        address,
                        provenance: Provenance::Title,
                    } => {
                        report.title += 1;
                        Slot::Address(address as u64)
                    }
                    Resolution::Found { address, .. } if !swap => {
                        report.ours += 1;
                        Slot::Address(address as u64)
                    }
                    Resolution::Found { address, .. } => {
                        report.ours += 1;
                        let at = stubs.len();
                        code::mov_r11(&mut stubs, address as u64);
                        code::jmp_absolute(&mut stubs, thunk);
                        code::pad(&mut stubs, STUB);
                        Slot::Stub(at)
                    }
                    Resolution::Missing => {
                        let import: &'static MissingImport = Box::leak(Box::new(MissingImport {
                            dll: module.dll.clone(),
                            symbol: entry.symbol.to_string(),
                            calls: AtomicU64::new(0),
                        }));
                        report.missing.push(import);
                        let at = stubs.len();
                        code::mov_rcx(&mut stubs, import as *const MissingImport as u64);
                        let handler = missing_called as *const () as u64;
                        if swap {
                            code::mov_r11(&mut stubs, handler);
                            code::jmp_absolute(&mut stubs, thunk);
                        } else {
                            code::jmp_absolute(&mut stubs, handler);
                        }
                        code::pad(&mut stubs, STUB);
                        Slot::Stub(at)
                    }
                };
                slots.push((entry.iat_slot_rva, slot));
            }
        }
        let block = if stubs.is_empty() {
            0
        } else {
            code::emit(&stubs).map_err(MapError::Stubs)?
        };
        for (rva, slot) in slots {
            let value = match slot {
                Slot::Address(a) => a,
                Slot::Stub(at) => (block + at) as u64,
            };
            let rva = rva as usize;
            if !self.contains(rva, 8) {
                return Err(MapError::Headers("an import slot lies outside the image"));
            }
            // SAFETY: an import slot inside the image, still writable (the
            // image is protected after binding).
            unsafe { ((self.base() + rva) as *mut u64).write_unaligned(value) };
        }
        Ok(report)
    }
}

enum Slot {
    Address(u64),
    Stub(usize),
}
