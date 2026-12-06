//! The system under the process: Windows itself, or Wine on another system
//! (Linux, macOS), read once from the exports Wine's `ntdll` adds.
//!
//! On a Mac the layer runs as a Windows program under Wine (CrossOver,
//! Apple's Game Porting Toolkit, Whisky and the like), with D3D12 given by
//! D3DMetal and, on Apple silicon, x86-64 code by Rosetta 2. What differs
//! there (the advice when the host device lacks a feature, which folder the
//! pipeline cache keeps) asks [`on_macos`].

use std::sync::OnceLock;

/// Wine, and the system it runs on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wine {
    /// Wine's version (`wine_get_version`), e.g. `9.0`.
    pub version: String,
    /// The host's kernel name (`wine_get_host_version`): `Darwin` on macOS,
    /// `Linux` on Linux; empty if Wine does not say.
    pub system: String,
    /// The host kernel's release, e.g. `25.1.0` (Darwin 25: macOS 26).
    pub release: String,
}

impl Wine {
    /// Whether the host is macOS (Darwin).
    pub fn is_macos(&self) -> bool {
        self.system.eq_ignore_ascii_case("Darwin")
    }

    /// The macOS major version the Darwin release belongs to (Darwin 24 is
    /// macOS 15; from Darwin 25 Apple numbers macOS by year: 25 is macOS 26,
    /// 26 is macOS 27); `None` off macOS or for a release that does not
    /// parse.
    pub fn macos_major(&self) -> Option<u32> {
        if !self.is_macos() {
            return None;
        }
        macos_major_of(&self.release)
    }
}

/// The macOS major version of a Darwin release (`24.1.0` → 15,
/// `25.0.0` → 26).
pub fn macos_major_of(darwin_release: &str) -> Option<u32> {
    let darwin: u32 = darwin_release.trim().split('.').next()?.parse().ok()?;
    match darwin {
        20..=24 => Some(darwin - 9),
        25.. => Some(darwin + 1),
        _ => None,
    }
}

/// Wine, if the process runs under it (`ntdll` exports `wine_get_version`).
pub fn wine() -> Option<&'static Wine> {
    static WINE: OnceLock<Option<Wine>> = OnceLock::new();
    WINE.get_or_init(read).as_ref()
}

/// Whether the process runs under Wine, on any system.
pub fn on_wine() -> bool {
    wine().is_some()
}

/// Whether the process runs under Wine on macOS.
pub fn on_macos() -> bool {
    wine().is_some_and(Wine::is_macos)
}

/// One line for the log: `Windows`, or Wine's version and the system under it.
pub fn describe() -> String {
    describe_of(wine())
}

fn describe_of(wine: Option<&Wine>) -> String {
    let Some(wine) = wine else {
        return "Windows".to_owned();
    };
    let system = match (wine.system.as_str(), wine.macos_major()) {
        ("", _) => "an unknown system".to_owned(),
        (system, Some(major)) => format!("{system} {} (macOS {major})", wine.release),
        (system, None) if wine.release.is_empty() => system.to_owned(),
        (system, None) => format!("{system} {}", wine.release),
    };
    format!("Wine {} on {system}", wine.version)
}

#[cfg(windows)]
fn read() -> Option<Wine> {
    use std::ffi::{CStr, c_char};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

    /// A string Wine hands out, which lives as long as `ntdll`.
    fn text(at: *const c_char) -> String {
        if at.is_null() {
            return String::new();
        }
        // SAFETY: Wine returns NUL-terminated strings in `ntdll`'s own
        // storage, valid for the life of the process.
        unsafe { CStr::from_ptr(at) }.to_string_lossy().into_owned()
    }

    // SAFETY: `ntdll` is in every process; the lookups only read its export
    // table.
    let ntdll = unsafe { GetModuleHandleA(c"ntdll.dll".as_ptr().cast()) };
    if ntdll.is_null() {
        return None;
    }
    // SAFETY: as above.
    let version = unsafe { GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()) }?;
    // SAFETY: Wine's `const char * CDECL wine_get_version(void)`; on x86-64
    // CDECL is the one Windows calling convention.
    let version: unsafe extern "C" fn() -> *const c_char = unsafe { std::mem::transmute(version) };
    // SAFETY: takes nothing, returns a static string.
    let version = text(unsafe { version() });
    let (mut system, mut release) = (std::ptr::null(), std::ptr::null());
    // SAFETY: as above.
    if let Some(host) = unsafe { GetProcAddress(ntdll, c"wine_get_host_version".as_ptr().cast()) } {
        // SAFETY: Wine's `void CDECL wine_get_host_version(const char **sysname,
        // const char **release)`, which writes two static strings.
        let host: unsafe extern "C" fn(*mut *const c_char, *mut *const c_char) =
            unsafe { std::mem::transmute(host) };
        // SAFETY: both pointers name live locals.
        unsafe { host(&mut system, &mut release) };
    }
    Some(Wine {
        version,
        system: text(system),
        release: text(release),
    })
}

#[cfg(not(windows))]
fn read() -> Option<Wine> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wine(system: &str, release: &str) -> Wine {
        Wine {
            version: "9.0".to_owned(),
            system: system.to_owned(),
            release: release.to_owned(),
        }
    }

    #[test]
    fn darwin_releases_name_their_macos() {
        assert_eq!(macos_major_of("20.6.0"), Some(11));
        assert_eq!(macos_major_of("23.4.0"), Some(14));
        assert_eq!(macos_major_of("24.1.0"), Some(15));
        assert_eq!(macos_major_of("25.0.0"), Some(26));
        assert_eq!(macos_major_of("26.2"), Some(27));
        assert_eq!(macos_major_of("19.6.0"), None);
        assert_eq!(macos_major_of(""), None);
        assert_eq!(macos_major_of("x.y"), None);
    }

    #[test]
    fn only_darwin_is_macos() {
        assert!(wine("Darwin", "25.1.0").is_macos());
        assert_eq!(wine("Darwin", "25.1.0").macos_major(), Some(26));
        assert!(!wine("Linux", "6.8.0").is_macos());
        assert_eq!(wine("Linux", "25.1.0").macos_major(), None);
        assert!(!wine("", "").is_macos());
    }

    #[test]
    fn descriptions() {
        assert_eq!(describe_of(None), "Windows");
        assert_eq!(
            describe_of(Some(&wine("Darwin", "26.0.0"))),
            "Wine 9.0 on Darwin 26.0.0 (macOS 27)"
        );
        assert_eq!(
            describe_of(Some(&wine("Linux", "6.8.0"))),
            "Wine 9.0 on Linux 6.8.0"
        );
        assert_eq!(
            describe_of(Some(&wine("", ""))),
            "Wine 9.0 on an unknown system"
        );
    }
}
