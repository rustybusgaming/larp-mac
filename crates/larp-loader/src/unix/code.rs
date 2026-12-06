//! Code of ours made at run time: the stubs that lead an import to the gs
//! thunk, written once into fresh pages that are then made executable and
//! never written again (so no thread ever runs code on a page being
//! written).

use std::io;
use std::ptr::null_mut;

/// The system's page size.
pub(crate) fn page_size() -> usize {
    // SAFETY: sysconf reads a constant.
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    usize::try_from(size)
        .ok()
        .filter(|&s| s >= 0x1000)
        .unwrap_or(0x1000)
}

/// Copies `bytes` to new pages, makes them executable and returns their
/// address. The pages are never freed: code of the title may hold their
/// addresses for as long as the process runs.
pub(crate) fn emit(bytes: &[u8]) -> io::Result<usize> {
    let page = page_size();
    let len = bytes.len().max(1).div_ceil(page) * page;
    // SAFETY: a fresh private mapping; nothing else refers to it.
    let at = unsafe {
        libc::mmap(
            null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANON,
            -1,
            0,
        )
    };
    if at == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `at` has `len >= bytes.len()` writable bytes.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast::<u8>(), bytes.len()) };
    // SAFETY: the mapping made above, whole.
    if unsafe { libc::mprotect(at, len, libc::PROT_READ | libc::PROT_EXEC) } != 0 {
        let error = io::Error::last_os_error();
        // SAFETY: as above; nothing has its address yet.
        unsafe { libc::munmap(at, len) };
        return Err(error);
    }
    Ok(at as usize)
}

/// `mov rcx, value`.
pub(crate) fn mov_rcx(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&[0x48, 0xb9]);
    out.extend_from_slice(&value.to_le_bytes());
}

/// `mov r11, value`.
pub(crate) fn mov_r11(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&[0x49, 0xbb]);
    out.extend_from_slice(&value.to_le_bytes());
}

/// `jmp [rip + 0]` with the target in the eight bytes after it: reaches
/// any address, and changes no register.
pub(crate) fn jmp_absolute(out: &mut Vec<u8>, target: u64) {
    out.extend_from_slice(&[0xff, 0x25, 0, 0, 0, 0]);
    out.extend_from_slice(&target.to_le_bytes());
}

/// Pads `out` with `int3` to a multiple of `align`.
pub(crate) fn pad(out: &mut Vec<u8>, align: usize) {
    while !out.len().is_multiple_of(align) {
        out.push(0xcc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings() {
        let mut out = Vec::new();
        mov_rcx(&mut out, 0x1122_3344_5566_7788);
        mov_r11(&mut out, 0x99);
        jmp_absolute(&mut out, 0xabcd);
        assert_eq!(
            out,
            [
                0x48, 0xb9, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, // mov rcx
                0x49, 0xbb, 0x99, 0, 0, 0, 0, 0, 0, 0, // mov r11
                0xff, 0x25, 0, 0, 0, 0, 0xcd, 0xab, 0, 0, 0, 0, 0, 0, // jmp [rip]
            ]
        );
        pad(&mut out, 16);
        assert_eq!(out.len(), 48);
        assert!(out[34..].iter().all(|&b| b == 0xcc));
    }

    #[test]
    fn emitted_code_runs() {
        // mov eax, 42; ret
        let at = emit(&[0xb8, 42, 0, 0, 0, 0xc3]).unwrap();
        // SAFETY: the bytes above are a complete function of no arguments.
        let f: extern "C" fn() -> u32 = unsafe { std::mem::transmute(at) };
        assert_eq!(f(), 42);
    }
}
