//! Mapping an image: its bytes where its RVAs say, relocated for where it
//! landed, with a static TLS slot, then protected section by section.

use std::io;
use std::ptr::null_mut;

use larp_pe::layout::{self, dir};
use larp_pe::{ImageInfo, PeError};

use super::code::page_size;
use super::thread::{self, ThreadError, TlsTemplate};

#[derive(Debug, thiserror::Error)]
pub enum MapError {
    #[error(transparent)]
    Pe(#[from] PeError),
    #[error("the image's headers cannot be read: {0}")]
    Headers(&'static str),
    #[error("cannot reserve {size:#x} bytes for the image: {source}")]
    Reserve { size: usize, source: io::Error },
    #[error("the image has no relocations and its base {0:#x} is taken")]
    Fixed(u64),
    #[error("section {0:?} lies outside the image or the file")]
    Section(String),
    #[error("base relocation of type {kind} at RVA {rva:#x} is not supported")]
    RelocationKind { kind: u16, rva: u32 },
    #[error("the base relocation table is malformed at RVA {0:#x}")]
    RelocationTable(u32),
    #[error("the TLS directory is malformed: {0}")]
    Tls(&'static str),
    #[error(transparent)]
    Thread(#[from] ThreadError),
    #[error("cannot protect the image: {0}")]
    Protect(io::Error),
    #[error("cannot make the import stubs: {0}")]
    Stubs(io::Error),
}

/// Where [`map()`] puts an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// At the base its headers ask for when that range is free, else
    /// anywhere (relocated).
    Preferred,
    /// Wherever the system puts it (relocated unless that happens to be the
    /// preferred base). For tests of relocation.
    Anywhere,
}

/// An image mapped into the process. It stays mapped for as long as the
/// process runs: its code and data may be referred to from anywhere.
#[derive(Debug)]
pub struct Image {
    base: usize,
    size: usize,
    info: ImageInfo,
    tls_index: Option<u32>,
}

/// `IMAGE_SCN_MEM_EXECUTE`, `_READ`, `_WRITE`.
const SCN_EXECUTE: u32 = 0x2000_0000;
const SCN_READ: u32 = 0x4000_0000;
const SCN_WRITE: u32 = 0x8000_0000;

/// `IMAGE_REL_BASED_ABSOLUTE`, `_HIGHLOW`, `_DIR64`.
const REL_ABSOLUTE: u16 = 0;
const REL_HIGHLOW: u16 = 3;
const REL_DIR64: u16 = 10;

/// Maps the PE32+ x86-64 image `bytes` (a file's contents) into the
/// process: headers and sections copied, base relocations applied, static
/// TLS registered. Its imports are bound by [`Image::bind`], then its
/// pages protected by [`Image::protect`]; until then all of it is
/// writable and none of it executable.
pub fn map(bytes: &[u8], placement: Placement) -> Result<Image, MapError> {
    let info = ImageInfo::parse(bytes)?;
    let page = page_size();
    let size = (info.size_of_image as usize).div_ceil(page) * page;
    if size == 0 {
        return Err(MapError::Headers("SizeOfImage is 0"));
    }
    let preferred = usize::try_from(info.image_base).ok();
    let wanted = match placement {
        Placement::Preferred => preferred,
        Placement::Anywhere => None,
    };
    let base = reserve(size, wanted).map_err(|source| MapError::Reserve { size, source })?;
    let image = Image {
        base,
        size,
        info,
        tls_index: None,
    };
    if Some(base) != preferred && !image.info.has_relocations {
        image.unmap();
        return Err(MapError::Fixed(image.info.image_base));
    }
    match image.fill(bytes) {
        Ok(tls_index) => Ok(Image { tls_index, ..image }),
        Err(e) => {
            image.unmap();
            Err(e)
        }
    }
}

/// Reserves `size` bytes, readable and writable, at `at` if given and free,
/// else anywhere.
fn reserve(size: usize, at: Option<usize>) -> io::Result<usize> {
    let flags = libc::MAP_PRIVATE | libc::MAP_ANON;
    let prot = libc::PROT_READ | libc::PROT_WRITE;
    if let Some(at) = at {
        // Never displace a mapping that is there: on Linux the kernel
        // refuses (MAP_FIXED_NOREPLACE, a hint on kernels before 4.17), on
        // macOS it is a hint. Either way, check where it landed.
        #[cfg(target_os = "linux")]
        let hinted = flags | libc::MAP_FIXED_NOREPLACE;
        #[cfg(not(target_os = "linux"))]
        let hinted = flags;
        // SAFETY: a new private mapping; it replaces nothing.
        let p = unsafe { libc::mmap(at as *mut _, size, prot, hinted, -1, 0) };
        if p != libc::MAP_FAILED {
            if p as usize == at {
                return Ok(at);
            }
            // SAFETY: the mapping just made, which nothing refers to.
            unsafe { libc::munmap(p, size) };
        }
    }
    // SAFETY: as above.
    let p = unsafe { libc::mmap(null_mut(), size, prot, flags, -1, 0) };
    if p == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    Ok(p as usize)
}

impl Image {
    /// Where the image is.
    pub fn base(&self) -> usize {
        self.base
    }

    /// Its size in memory (`SizeOfImage`, rounded up to pages).
    pub fn size(&self) -> usize {
        self.size
    }

    /// What its headers say (read from the file, at the preferred base).
    pub fn info(&self) -> &ImageInfo {
        &self.info
    }

    /// Whether it lies away from its preferred base (and was relocated).
    pub fn relocated(&self) -> bool {
        self.base as u64 != self.info.image_base
    }

    /// The index of its static TLS (the value of `_tls_index`), if it has
    /// any.
    pub fn tls_index(&self) -> Option<u32> {
        self.tls_index
    }

    /// The address of an export by name; `None` if there is none, or it is
    /// forwarded to another DLL.
    pub fn export(&self, name: &str) -> Option<usize> {
        self.info
            .exports
            .iter()
            .find(|e| e.name.as_deref() == Some(name))
            .and_then(|e| e.rva)
            .map(|rva| self.base + rva as usize)
    }

    /// The address of its entry point, if it has one.
    pub fn entry(&self) -> Option<usize> {
        (self.info.entry_rva != 0).then(|| self.base + self.info.entry_rva as usize)
    }

    /// Whether `[rva, rva + len)` lies inside the image.
    pub(crate) fn contains(&self, rva: usize, len: usize) -> bool {
        rva.checked_add(len).is_some_and(|end| end <= self.size)
    }

    fn unmap(&self) {
        // SAFETY: the mapping `reserve` made for this image, which no code
        // has run from yet.
        unsafe { libc::munmap(self.base as *mut _, self.size) };
    }

    /// Copies the headers and sections, relocates, registers static TLS.
    fn fill(&self, bytes: &[u8]) -> Result<Option<u32>, MapError> {
        let opt =
            layout::optional_header_offset(bytes).ok_or(MapError::Headers("no optional header"))?;
        let headers = layout::read_u32(bytes, opt + layout::OPT_SIZE_OF_HEADERS)
            .ok_or(MapError::Headers("no SizeOfHeaders"))? as usize;
        let headers = headers.min(bytes.len()).min(self.size);
        self.write(0, &bytes[..headers]);

        for s in &self.info.sections {
            let len = match s.virtual_size {
                0 => s.file_size,
                v => v.min(s.file_size),
            } as usize;
            let (rva, from) = (s.rva as usize, s.file_offset as usize);
            let data = from
                .checked_add(len)
                .and_then(|end| bytes.get(from..end))
                .filter(|_| self.contains(rva, len))
                .ok_or_else(|| MapError::Section(s.name.trim_end_matches('\0').to_owned()))?;
            self.write(rva, data);
        }

        let delta = (self.base as u64).wrapping_sub(self.info.image_base);
        if delta != 0 {
            self.relocate(bytes, delta)?;
            // As Windows does: the headers in memory name where it is.
            self.write(
                opt + layout::OPT_IMAGE_BASE,
                &(self.base as u64).to_le_bytes(),
            );
        }
        if !self.info.is_dll() {
            thread::set_process_image(self.base);
        }
        self.register_tls()
    }

    fn write(&self, rva: usize, data: &[u8]) {
        debug_assert!(self.contains(rva, data.len()));
        // SAFETY: inside the image's writable mapping (checked by callers).
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), (self.base + rva) as *mut u8, data.len())
        };
    }

    fn read_u32(&self, rva: usize) -> Option<u32> {
        self.contains(rva, 4)
            // SAFETY: inside the image's readable mapping.
            .then(|| unsafe { ((self.base + rva) as *const u32).read_unaligned() })
    }

    fn read_u64(&self, rva: usize) -> Option<u64> {
        self.contains(rva, 8)
            // SAFETY: as above.
            .then(|| unsafe { ((self.base + rva) as *const u64).read_unaligned() })
    }

    /// The RVA of a VA the image holds (relocated), if it is inside.
    fn rva_of(&self, va: u64) -> Option<usize> {
        let rva = usize::try_from(va.checked_sub(self.base as u64)?).ok()?;
        (rva < self.size).then_some(rva)
    }

    /// Applies the base relocations for an image `delta` bytes away from
    /// its preferred base.
    fn relocate(&self, bytes: &[u8], delta: u64) -> Result<(), MapError> {
        let Some(d) = layout::data_directory_offset(bytes, dir::BASERELOC) else {
            return Ok(());
        };
        let (Some(rva), Some(size)) = (layout::read_u32(bytes, d), layout::read_u32(bytes, d + 4))
        else {
            return Ok(());
        };
        let (start, end) = (rva as usize, rva as usize + size as usize);
        if size == 0 || !self.contains(start, size as usize) {
            return Ok(());
        }
        let mut at = start;
        while at + 8 <= end {
            let bad = || MapError::RelocationTable(at as u32);
            let page = self.read_u32(at).ok_or_else(bad)? as usize;
            let block = self.read_u32(at + 4).ok_or_else(bad)? as usize;
            if block < 8 || at + block > end {
                return Err(bad());
            }
            for entry in (at + 8..at + block - 1).step_by(2) {
                // SAFETY: inside the relocation table, which is inside the
                // image.
                let e = unsafe { ((self.base + entry) as *const u16).read_unaligned() };
                let (kind, target) = (e >> 12, page + usize::from(e & 0xfff));
                match kind {
                    REL_ABSOLUTE => {}
                    REL_DIR64 => {
                        let v = self.read_u64(target).ok_or_else(bad)?;
                        self.write(target, &v.wrapping_add(delta).to_le_bytes());
                    }
                    REL_HIGHLOW => {
                        let v = self.read_u32(target).ok_or_else(bad)?;
                        self.write(target, &v.wrapping_add(delta as u32).to_le_bytes());
                    }
                    kind => {
                        return Err(MapError::RelocationKind {
                            kind,
                            rva: target as u32,
                        });
                    }
                }
            }
            at += block;
        }
        Ok(())
    }

    /// Gives the image's static TLS an index and writes it to the image's
    /// `_tls_index`.
    fn register_tls(&self) -> Result<Option<u32>, MapError> {
        let Some(tls) = &self.info.tls else {
            return Ok(None);
        };
        let d = tls.directory_rva as usize;
        let field = |offset: usize| {
            self.read_u64(d + offset)
                .ok_or(MapError::Tls("directory outside the image"))
        };
        let (start, end, index_va) = (field(0)?, field(8)?, field(16)?);
        let zero_fill = self
            .read_u32(d + 32)
            .ok_or(MapError::Tls("directory outside the image"))?;
        let characteristics = self
            .read_u32(d + 36)
            .ok_or(MapError::Tls("directory outside the image"))?;
        let index_rva = self
            .rva_of(index_va)
            .ok_or(MapError::Tls("_tls_index outside the image"))?;
        let len = end
            .checked_sub(start)
            .ok_or(MapError::Tls("template ends before it starts"))? as usize;
        let template = if len == 0 {
            0
        } else {
            let rva = self.rva_of(start).filter(|&r| self.contains(r, len));
            self.base + rva.ok_or(MapError::Tls("template outside the image"))?
        };
        // IMAGE_SCN_ALIGN_*: 1 << (n - 1) bytes for n in bits 20..24.
        let align = match (characteristics >> 20) & 0xf {
            0 => 16,
            n => (1usize << (n - 1)).max(16),
        };
        let index = thread::add_tls(TlsTemplate {
            start: template,
            len,
            zero_fill: zero_fill as usize,
            align,
        })?;
        if !self.contains(index_rva, 4) {
            return Err(MapError::Tls("_tls_index outside the image"));
        }
        self.write(index_rva, &index.to_le_bytes());
        Ok(Some(index))
    }

    /// Gives every page the protection of the sections on it (the union, if
    /// several share a page); the headers and gaps are read-only. Call it
    /// after [`Image::bind`], which writes the import slots.
    pub fn protect(&self) -> Result<(), MapError> {
        let page = page_size();
        let mut prot = vec![libc::PROT_READ; self.size / page];
        for s in &self.info.sections {
            let c = s.characteristics;
            let mut p = 0;
            if c & (SCN_READ | SCN_EXECUTE | SCN_WRITE) != 0 {
                p |= libc::PROT_READ;
            }
            if c & SCN_WRITE != 0 {
                p |= libc::PROT_WRITE;
            }
            if c & SCN_EXECUTE != 0 {
                p |= libc::PROT_EXEC;
            }
            let len = s.virtual_size.max(s.file_size) as usize;
            let first = s.rva as usize / page;
            let last = (s.rva as usize + len).div_ceil(page).min(prot.len());
            for p_ in prot.iter_mut().take(last).skip(first) {
                *p_ |= p;
            }
        }
        let mut i = 0;
        while i < prot.len() {
            let run = prot[i..].iter().take_while(|&&p| p == prot[i]).count();
            // SAFETY: pages of the image's own mapping.
            let r =
                unsafe { libc::mprotect((self.base + i * page) as *mut _, run * page, prot[i]) };
            if r != 0 {
                return Err(MapError::Protect(io::Error::last_os_error()));
            }
            i += run;
        }
        Ok(())
    }

    /// Runs the image's TLS callbacks and, for a DLL, its entry point
    /// (`DllMain`) with `DLL_PROCESS_ATTACH`, on this thread. `Ok(false)`
    /// if `DllMain` returned `FALSE`.
    pub fn attach(&self) -> Result<bool, MapError> {
        let base = self.base as u64;
        let reason = u64::from(crate::DLL_PROCESS_ATTACH);
        if let Some(tls) = &self.info.tls {
            for &rva in &tls.callback_rvas {
                // SAFETY: the image's own callback, with the arguments
                // Windows gives it.
                unsafe { thread::call(self.base + rva as usize, &[base, reason, 0]) }?;
            }
        }
        match self.entry() {
            Some(entry) if self.info.is_dll() => {
                // SAFETY: as above, for `DllMain`.
                let ok = unsafe { thread::call(entry, &[base, reason, 0]) }?;
                Ok(ok as u32 != 0)
            }
            _ => Ok(true),
        }
    }
}
