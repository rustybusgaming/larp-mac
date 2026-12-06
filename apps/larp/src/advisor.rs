//! Startup hardware & driver health advisor for `larp`.
//!
//! Checks (read-only, sub-millisecond, no admin required):
//! 1. Whether an NVIDIA GPU still has the default 512 MiB shader heap (`0x001ABC0F`),
//!    which can cause `0x887A0005` Device Lost crashes.
//! 2. Whether desktop RAM is running below its SMBIOS rated speed (XMP/EXPO off).
//!
//! Under Wine on macOS neither means anything; there it checks instead what
//! the title's x86-64 code needs of Rosetta 2 (`mac_advice`). Under any Wine
//! it first checks that the Wine has the memory placeholders larp maps the
//! title's memory with (`placeholders`): older ones do not.
//!
//! Set `LARP_NO_ADVISOR=1` to silence.

#[cfg(windows)]
pub fn check() {
    if std::env::var("LARP_NO_ADVISOR").is_ok_and(|v| v.trim() == "1") {
        return;
    }

    // Under Wine: a Wine too old for larp's memory says so here, not as a
    // fault in the title later.
    if larp_core::host::on_wine()
        && let Err(step) = placeholders()
    {
        eprintln!(
            "{}",
            larp_core::i18n::format("advisor.wine_no_placeholders", &[&larp_core::host::describe(), &step])
        );
    }

    // Under Wine on a Mac: the system, and what Rosetta 2 needs.
    if let Some(wine) = larp_core::host::wine().filter(|w| w.is_macos()) {
        eprintln!("{}", larp_core::i18n::format("advisor.mac_host", &[&larp_core::host::describe()]));
        let avx2 = std::arch::is_x86_feature_detected!("avx2");
        for line in mac_advice(wine.macos_major(), avx2, rosetta()) {
            eprintln!("{line}");
        }
        return;
    }

    // 1. NVIDIA shader heap check
    let own = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "larp.exe".to_owned());
    if let Some(heap_mb) = crate::nvprofile::query_heap_mb(&own) {
        if heap_mb.is_none_or(|mb| mb < 1024) {
            eprintln!("{}", larp_core::i18n::text("advisor.nv_heap_warn"));
            eprintln!("{}", larp_core::i18n::text("advisor.nv_heap_fix"));
        }
    }

    // 2. SMBIOS Type 17 RAM speed vs rated speed check (XMP/EXPO off detection)
    if let Some((configured, rated)) = check_ram_below_rated() {
        eprintln!("{}", larp_core::i18n::format("advisor.ram_below_rated", &[&configured, &rated]));
    }
}

#[cfg(not(windows))]
pub fn check() {}

/// What a Mac needs for the title's code: Rosetta 2 runs AVX2 code (which
/// a Zen 2 build uses throughout) from macOS 15 on, and reports AVX2 to
/// CPUID only with `ROSETTA_ADVERTISE_AVX=1`; without that, code that asks
/// first (larp's own copies, its hashing and inflating) takes its slower
/// paths. `macos` is the macOS major version, `avx2` whether CPUID reports
/// it, `rosetta` whether the CPU is Rosetta's.
fn mac_advice(macos: Option<u32>, avx2: bool, rosetta: bool) -> Vec<String> {
    match macos {
        Some(major) if rosetta && major < 15 => {
            vec![larp_core::i18n::format("advisor.mac_old_rosetta", &[&major])]
        }
        _ if !avx2 => vec![larp_core::i18n::text("advisor.mac_no_avx2").to_owned()],
        _ => Vec::new(),
    }
}

/// Whether the host has the memory placeholders the title's memory is
/// mapped with (`larp_hle` `xmem`): a reservation as a placeholder
/// (`VirtualAlloc2`, `MEM_RESERVE_PLACEHOLDER`), split in two
/// (`MEM_PRESERVE_PLACEHOLDER`), and a section's view in place of one half
/// (`MapViewOfFile3`, `MEM_REPLACE_PLACEHOLDER`), written and read. The
/// error names the step that failed. Everything is given back.
#[cfg(windows)]
fn placeholders() -> Result<(), &'static str> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER, MEM_RESERVE,
        MEM_RESERVE_PLACEHOLDER, MapViewOfFile3, PAGE_NOACCESS, PAGE_READWRITE, UnmapViewOfFile, VirtualAlloc2,
        VirtualFree,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    const HALF: usize = 64 << 10;

    // SAFETY: a reservation of our own, split, mapped and given back here;
    // nothing else knows its address.
    unsafe {
        let process = GetCurrentProcess();
        let at = VirtualAlloc2(
            process,
            std::ptr::null(),
            2 * HALF,
            MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
            PAGE_NOACCESS,
            std::ptr::null_mut(),
            0,
        );
        if at.is_null() {
            return Err("VirtualAlloc2 MEM_RESERVE_PLACEHOLDER");
        }
        let second = at.cast::<u8>().add(HALF).cast::<c_void>();
        if VirtualFree(at, HALF, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER) == 0 {
            VirtualFree(at, 0, MEM_RELEASE);
            return Err("VirtualFree MEM_PRESERVE_PLACEHOLDER");
        }
        let section =
            CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, 0, HALF as u32, std::ptr::null());
        let result = if section.is_null() {
            VirtualFree(at, 0, MEM_RELEASE);
            Err("CreateFileMappingW")
        } else {
            let view = MapViewOfFile3(
                section,
                process,
                at,
                0,
                HALF,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                std::ptr::null_mut(),
                0,
            );
            let result = if view.Value != at {
                Err("MapViewOfFile3 MEM_REPLACE_PLACEHOLDER")
            } else {
                at.cast::<u8>().write_volatile(0x5a);
                if at.cast::<u8>().read_volatile() == 0x5a { Ok(()) } else { Err("a placeholder's view") }
            };
            if view.Value.is_null() {
                VirtualFree(at, 0, MEM_RELEASE);
            } else {
                UnmapViewOfFile(view);
                if view.Value != at {
                    VirtualFree(at, 0, MEM_RELEASE);
                }
            }
            CloseHandle(section);
            result
        };
        VirtualFree(second, 0, MEM_RELEASE);
        result
    }
}

/// Whether the CPU is Rosetta 2's: its brand string (CPUID) names
/// `VirtualApple`.
#[cfg(windows)]
fn rosetta() -> bool {
    use std::arch::x86_64::__cpuid;
    // SAFETY: (where the intrinsic is unsafe) CPUID is there on every
    // x86-64 processor, and its leaves past the highest it names give no
    // fault, only figures of no meaning.
    #[allow(unused_unsafe)]
    let cpuid = |leaf: u32| unsafe { __cpuid(leaf) };
    if cpuid(0x8000_0000).eax < 0x8000_0004 {
        return false;
    }
    let brand: Vec<u8> = (0x8000_0002u32..=0x8000_0004)
        .flat_map(|leaf| {
            let r = cpuid(leaf);
            [r.eax, r.ebx, r.ecx, r.edx].into_iter().flat_map(u32::to_le_bytes)
        })
        .collect();
    is_rosetta_brand(&brand)
}

/// Whether a CPUID brand string is Rosetta 2's (`VirtualApple @ 2.50GHz`).
fn is_rosetta_brand(brand: &[u8]) -> bool {
    String::from_utf8_lossy(brand).contains("VirtualApple")
}

/// Reads SMBIOS Type 17 (Memory Device) tables via `GetSystemFirmwareTable('RSMB', 0)`.
/// Returns `Some((configured_mts, rated_mts))` if any populated DIMM is running
/// meaningfully below its rated speed (e.g., 2133 vs 3200 MT/s).
#[cfg(windows)]
fn check_ram_below_rated() -> Option<(u16, u16)> {
    const RSMB: u32 = u32::from_be_bytes(*b"RSMB");
    unsafe extern "system" {
        fn GetSystemFirmwareTable(
            provider: u32,
            id: u32,
            buf: *mut u8,
            size: u32,
        ) -> u32;
    }
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) };
    if !(16..=4 * 1024 * 1024).contains(&size) {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let got = unsafe { GetSystemFirmwareTable(RSMB, 0, buf.as_mut_ptr(), size) };
    if got < 16 || got > size {
        return None;
    }
    // RawSMBIOSData header is 8 bytes; table data starts at offset 8.
    parse_smbios_ram_below_rated(&buf[8..got as usize])
}

/// Parses raw SMBIOS table bytes (after the 8-byte `RawSMBIOSData` header)
/// for Type 17 (Memory Device) entries running meaningfully below their rated
/// speed.
fn parse_smbios_ram_below_rated(data: &[u8]) -> Option<(u16, u16)> {
    let mut i = 0usize;
    let mut worst: Option<(u16, u16)> = None;
    while i + 4 <= data.len() {
        let kind = data[i];
        let len = data[i + 1] as usize;
        if len < 4 || i + len > data.len() {
            break;
        }
        // SMBIOS Type 17: Memory Device
        // Offset 0x0C: Size (u16; 0 = empty slot, 0xFFFF = unknown)
        // Offset 0x15: Speed (rated MT/s, u16)
        // Offset 0x20: Configured Memory Speed (MT/s, u16, SMBIOS 2.7+)
        if kind == 17 && len >= 0x22 {
            let mem_size = u16::from_le_bytes([data[i + 0x0C], data[i + 0x0D]]);
            let rated = u16::from_le_bytes([data[i + 0x15], data[i + 0x16]]);
            let configured = u16::from_le_bytes([data[i + 0x20], data[i + 0x21]]);
            if mem_size != 0
                && mem_size != 0xFFFF
                && (2400..20000).contains(&rated)
                && configured >= 1600
                && configured.saturating_add(200) < rated
            {
                worst = Some(match worst {
                    Some((c, r)) if c <= configured => (c, r),
                    _ => (configured, rated),
                });
            }
        }
        // Advance past formatted area + double-NUL string section.
        let mut j = i + len;
        let mut terminated = false;
        while j + 1 < data.len() {
            if data[j] == 0 && data[j + 1] == 0 {
                j += 2;
                terminated = true;
                break;
            }
            j += 1;
        }
        if !terminated {
            break;
        }
        i = j;
    }
    worst
}

#[cfg(test)]
mod mac_tests {
    use super::{is_rosetta_brand, mac_advice};

    #[test]
    fn rosetta_before_macos_15_cannot_run_avx2() {
        let advice = mac_advice(Some(14), false, true);
        assert_eq!(advice.len(), 1);
        assert!(advice[0].contains("macOS 14"), "{advice:?}");
    }

    #[test]
    fn missing_avx2_asks_for_rosetta_advertise() {
        let advice = mac_advice(Some(27), false, true);
        assert_eq!(advice.len(), 1);
        assert!(advice[0].contains("ROSETTA_ADVERTISE_AVX=1"), "{advice:?}");
    }

    #[test]
    fn nothing_to_say_with_avx2() {
        assert!(mac_advice(Some(27), true, true).is_empty());
        // An Intel Mac: no Rosetta, AVX2 from the CPU itself.
        assert!(mac_advice(Some(14), true, false).is_empty());
    }

    /// Windows has placeholders (version 1803 on): the probe must pass
    /// there, or it would warn where nothing is wrong.
    #[cfg(windows)]
    #[test]
    fn placeholders_on_windows() {
        assert_eq!(super::placeholders(), Ok(()));
    }

    #[test]
    fn rosetta_brand() {
        assert!(is_rosetta_brand(b"VirtualApple @ 2.50GHz processor\0\0"));
        assert!(!is_rosetta_brand(b"Intel(R) Core(TM) i9-9980HK CPU @ 2.40GHz"));
        assert!(!is_rosetta_brand(b""));
    }
}

#[cfg(test)]
mod tests {
    use super::parse_smbios_ram_below_rated;

    fn type17(mem_size: u16, rated: u16, configured: u16, strings: &[u8]) -> Vec<u8> {
        let mut t = vec![0u8; 0x28];
        t[0] = 17;
        t[1] = t.len() as u8;
        t[0x0C..0x0E].copy_from_slice(&mem_size.to_le_bytes());
        t[0x15..0x17].copy_from_slice(&rated.to_le_bytes());
        t[0x20..0x22].copy_from_slice(&configured.to_le_bytes());
        if strings.is_empty() {
            t.extend_from_slice(&[0, 0]);
        } else {
            t.extend_from_slice(strings);
            t.push(0);
        }
        t
    }

    #[test]
    fn detects_xmp_off_and_picks_slowest_populated_dimm() {
        let mut table = Vec::new();
        // Type 0 header with a string section before Type 17 entries.
        table.extend_from_slice(&[0, 8, 0, 0, 0, 0, 0, 0]);
        table.extend_from_slice(b"BIOS\0\0");
        // Populated DIMM at rated speed (3200/3200): no warning.
        table.extend_from_slice(&type17(16384, 3200, 3200, b"DIMM_A1\0"));
        assert_eq!(parse_smbios_ram_below_rated(&table), None);

        // Add two underclocked DIMMs: 2666/3600 and 2133/3200 -> reports slowest (2133, 3200).
        table.extend_from_slice(&type17(16384, 3600, 2666, b"DIMM_A2\0"));
        table.extend_from_slice(&type17(16384, 3200, 2133, b"DIMM_B2\0"));
        assert_eq!(parse_smbios_ram_below_rated(&table), Some((2133, 3200)));
    }

    #[test]
    fn ignores_empty_and_unknown_size_slots() {
        let mut table = Vec::new();
        table.extend_from_slice(&type17(0, 3200, 2133, &[]));
        table.extend_from_slice(&type17(0xFFFF, 3200, 2133, &[]));
        assert_eq!(parse_smbios_ram_below_rated(&table), None);
    }

    #[test]
    fn ignores_out_of_range_configured_speeds_without_overflowing() {
        for configured in [u16::MAX - 100, u16::MAX] {
            let table = type17(16384, 3200, configured, &[]);
            assert_eq!(parse_smbios_ram_below_rated(&table), None);
        }
    }

    #[test]
    fn handles_truncated_and_malformed_tables_without_panicking() {
        assert_eq!(parse_smbios_ram_below_rated(&[]), None);
        assert_eq!(parse_smbios_ram_below_rated(&[17, 2, 0, 0]), None);
        assert_eq!(parse_smbios_ram_below_rated(&[17, 0x28, 0, 0, 0, 0]), None);
        // Valid Type 17 header without double-NUL terminator terminates cleanly.
        let mut unterminated = type17(16384, 3200, 2133, &[]);
        unterminated.pop();
        assert_eq!(parse_smbios_ram_below_rated(&unterminated), Some((2133, 3200)));
    }
}
