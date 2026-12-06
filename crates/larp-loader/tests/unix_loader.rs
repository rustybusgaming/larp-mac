//! The loader for macOS and Linux (`larp_loader::unix`) on a real Windows
//! x64 DLL: `fixtures/unix/fixture.dll`, built from `fixture.c` beside it
//! (see there for what each export exercises).

#![cfg(all(unix, target_arch = "x86_64"))]

use std::cell::Cell;
use std::ffi::CStr;

use larp_loader::unix::{self, Image, Placement};
use larp_loader::{ImportResolver, Provenance, Resolution};
use larp_pe::ImportSymbol;

const FIXTURE: &[u8] = include_bytes!("fixtures/unix/fixture.dll");

thread_local! {
    /// Touched by every host function: thread data of ours, which on macOS
    /// is only reachable once the gs thunk has given `gs` back.
    static HOST_CALLS: Cell<u64> = const { Cell::new(0) };
}

fn note_call() {
    HOST_CALLS.with(|c| c.set(c.get() + 1));
}

extern "win64" fn host_twice(x: i64) -> i64 {
    note_call();
    x * 2
}

extern "win64" fn host_sum6(a: i64, b: i64, c: i64, d: i64, e: i64, f: i64) -> i64 {
    note_call();
    a + 10 * b + 100 * c + 1000 * d + 10_000 * e + 100_000 * f
}

extern "win64" fn host_scale(x: f64, k: i64) -> f64 {
    note_call();
    x * k as f64
}

extern "win64" fn plus_one(x: i64) -> i64 {
    note_call();
    x + 1
}

/// `larphost.dll`: our functions, but `host_missing`.
struct Host;

impl ImportResolver for Host {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        assert!(dll.eq_ignore_ascii_case("larphost.dll"), "{dll}");
        let address = match symbol.to_string().as_str() {
            "host_twice" => host_twice as *const () as usize,
            "host_sum6" => host_sum6 as *const () as usize,
            "host_scale" => host_scale as *const () as usize,
            _ => return Resolution::Missing,
        };
        Resolution::Found {
            address,
            provenance: Provenance::Hle,
        }
    }
}

/// The fixture mapped, bound, protected and attached.
fn load(placement: Placement) -> (Image, unix::BindReport) {
    let image = unix::map(FIXTURE, placement).expect("map");
    let report = image.bind(&Host).expect("bind");
    image.protect().expect("protect");
    assert!(image.attach().expect("attach"), "DllMain returned FALSE");
    (image, report)
}

fn export(image: &Image, name: &str) -> usize {
    image
        .export(name)
        .unwrap_or_else(|| panic!("no export {name}"))
}

/// Calls an export with integer arguments.
fn call(image: &Image, name: &str, args: &[u64]) -> u64 {
    // SAFETY: the fixture's exports take what each test passes.
    unsafe { unix::call(export(image, name), args) }.expect("call")
}

#[test]
fn calls_with_register_stack_and_float_arguments() {
    let (image, _) = load(Placement::Anywhere);
    assert_eq!(call(&image, "add", &[40, 2]), 42);
    let ten: Vec<u64> = (1..=10).collect();
    assert_eq!(
        call(&image, "sum10", &ten),
        (1..=10u64).map(|v| v * v).sum::<u64>()
    );
    // SAFETY: `halve` takes and returns a double.
    let half = unsafe { unix::call_f64(export(&image, "halve"), &[5.0f64.to_bits()]) }.unwrap();
    assert_eq!(half, 2.5);
}

#[test]
fn relocates_wherever_it_lands() {
    let (first, _) = load(Placement::Preferred);
    let (second, _) = load(Placement::Anywhere);
    // Both cannot be at the preferred base.
    assert!(first.relocated() || second.relocated());
    assert_ne!(first.base(), second.base());
    for image in [&first, &second] {
        // `word` returns entries of a table of pointers, which only
        // relocation makes right.
        for (i, want) in ["larp", "native"].iter().enumerate() {
            let at = call(image, "word", &[i as u64]) as usize;
            assert!(at > image.base() && at < image.base() + image.size());
            // SAFETY: a NUL-terminated string in the image.
            assert_eq!(
                unsafe { CStr::from_ptr(at as *const _) }.to_str().unwrap(),
                *want
            );
        }
    }
}

#[test]
fn imports_reach_host_functions() {
    let (image, report) = load(Placement::Anywhere);
    assert_eq!(report.ours, 3);
    assert_eq!(report.title, 0);
    let before = HOST_CALLS.with(Cell::get);
    assert_eq!(call(&image, "call_twice", &[20]), 41);
    assert_eq!(call(&image, "call_sum6", &[]), 654_321);
    // SAFETY: `call_scale` takes and returns a double.
    let scaled =
        unsafe { unix::call_f64(export(&image, "call_scale"), &[1.5f64.to_bits()]) }.unwrap();
    assert_eq!(scaled, 4.5);
    assert_eq!(HOST_CALLS.with(Cell::get) - before, 3);
}

#[test]
fn missing_imports_report_their_calls() {
    let (image, report) = load(Placement::Anywhere);
    assert_eq!(report.missing.len(), 1);
    let missing = report.missing[0];
    assert_eq!(
        (missing.dll.as_str(), missing.symbol.as_str()),
        ("larphost.dll", "host_missing")
    );
    assert_eq!(missing.calls(), 0);
    // The stub returns 0; the fixture adds 100.
    assert_eq!(call(&image, "call_missing", &[]), 100);
    assert_eq!(call(&image, "call_missing", &[]), 100);
    assert_eq!(missing.calls(), 2);
}

#[test]
fn host_functions_can_be_handed_to_the_title() {
    let (image, _) = load(Placement::Anywhere);
    let f = unix::host_function(plus_one as *const () as usize).unwrap();
    assert_eq!(
        unix::host_function(plus_one as *const () as usize).unwrap(),
        f
    );
    assert_eq!(call(&image, "apply", &[f as u64, 4]), 50);
}

#[test]
fn static_tls_is_per_thread() {
    let (image, _) = load(Placement::Anywhere);
    assert!(image.tls_index().is_some());
    // `counter` starts at 5 in every thread.
    assert_eq!(call(&image, "bump", &[]), 6);
    assert_eq!(call(&image, "bump", &[]), 7);
    let bump = export(&image, "bump");
    let there = std::thread::spawn(move || {
        // SAFETY: `bump` takes nothing.
        unsafe { unix::call(bump, &[]) }.unwrap()
    })
    .join()
    .unwrap();
    assert_eq!(there, 6);
    assert_eq!(call(&image, "bump", &[]), 8);
    // Another copy of the image has its own TLS index and template.
    let (other, _) = load(Placement::Anywhere);
    assert_ne!(other.tls_index(), image.tls_index());
    assert_eq!(call(&other, "bump", &[]), 6);
}

#[test]
fn the_entry_point_and_tls_callbacks_ran() {
    let (image, _) = load(Placement::Anywhere);
    assert_eq!(call(&image, "attaches", &[]), 1);
    assert_eq!(call(&image, "tls_callbacks", &[]), 1);
}

#[test]
fn title_code_finds_its_thread_block_at_gs() {
    let (image, _) = load(Placement::Anywhere);
    let teb = call(&image, "teb_self", &[]) as usize;
    assert_eq!(teb, unix::current_teb().unwrap());
    // Over a page of locals: `__chkstk` reads the stack limit at gs:[0x10].
    assert_eq!(call(&image, "deep", &[3]), 4);
}

/// Each section's pages have the protection its flags ask for (Linux shows
/// them in `/proc/self/maps`).
#[cfg(target_os = "linux")]
#[test]
fn sections_get_their_protection() {
    let (image, _) = load(Placement::Anywhere);
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    let perms = |address: usize| -> String {
        maps.lines()
            .find_map(|line| {
                let (range, rest) = line.split_once(' ')?;
                let (from, to) = range.split_once('-')?;
                let (from, to) = (
                    usize::from_str_radix(from, 16).ok()?,
                    usize::from_str_radix(to, 16).ok()?,
                );
                (from <= address && address < to).then(|| rest[..4].to_owned())
            })
            .unwrap_or_else(|| panic!("{address:#x} is not mapped"))
    };
    let section = |name: &str| {
        let s = image
            .info()
            .sections
            .iter()
            .find(|s| s.name.trim_end_matches('\0') == name)
            .unwrap();
        image.base() + s.rva as usize
    };
    assert_eq!(perms(image.base()), "r--p", "headers");
    assert_eq!(perms(section(".text")), "r-xp");
    assert_eq!(
        perms(section(".rdata")),
        "r--p",
        "bound import slots are read-only"
    );
    assert_eq!(perms(section(".data")), "rw-p");
    assert_eq!(perms(section(".tls")), "rw-p");
}

/// What the crossings cost: a call into the title, and a title function
/// that calls one of ours (in `LARP_GS=swap`, two `gs` swaps each). Prints
/// nanoseconds per call; run with `--ignored --nocapture`.
#[test]
#[ignore = "benchmark"]
fn crossing_cost() {
    let (image, _) = load(Placement::Anywhere);
    let (add, twice) = (export(&image, "add"), export(&image, "call_twice"));
    let time = |f: &dyn Fn() -> u64| {
        const CALLS: u32 = 200_000;
        for _ in 0..1000 {
            f();
        }
        let start = std::time::Instant::now();
        for _ in 0..CALLS {
            std::hint::black_box(f());
        }
        start.elapsed().as_nanos() as f64 / f64::from(CALLS)
    };
    // SAFETY: `add` takes two integers, `call_twice` one.
    let into = time(&|| unsafe { unix::call(add, &[1, 2]) }.unwrap());
    let both = time(&|| unsafe { unix::call(twice, &[1]) }.unwrap());
    println!(
        "crossing cost on {}, gs {:?}: into the title and back {into:.0} ns; \
         and a call out to ours from there {:.0} ns more",
        std::env::consts::OS,
        unix::gs_mode(),
        both - into
    );
}
