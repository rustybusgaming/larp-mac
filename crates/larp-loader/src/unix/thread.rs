//! The Windows thread block (TEB) each thread gets for the title's code,
//! static TLS, and the two crossings between the title's code and ours:
//!
//! * [`call`] (through `enter`): from our code into the title's, on this
//!   thread, with up to [`MAX_ARGS`] arguments;
//! * from the title's code into a function of ours (an import, or a
//!   callback the title was given, [`host_function`]).
//!
//! How the title finds the TEB at `gs` is the [`GsMode`]. In
//! [`GsMode::Fixed`], the default, `gs` never moves and both crossings are
//! plain calls. In [`GsMode::Swap`] `gs` is moved at each crossing: `enter`
//! and the gs thunk (`host_thunk`) do it, both in assembly, so no compiled
//! code of ours runs while `gs` is the TEB but `set_base`, which only makes
//! the system call.

use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::code;

/// The most arguments [`call`] passes (and the gs thunk passes on).
pub const MAX_ARGS: usize = 16;

/// Offsets in the Windows x64 TEB.
mod field {
    pub const STACK_BASE: usize = 0x08;
    pub const STACK_LIMIT: usize = 0x10;
    pub const SELF: usize = 0x30;
    pub const PROCESS_ID: usize = 0x40;
    pub const THREAD_ID: usize = 0x48;
    pub const TLS_POINTER: usize = 0x58;
    pub const PEB: usize = 0x60;
    pub const DEALLOCATION_STACK: usize = 0x1478;
    /// Ours, past Windows' fields (which end at 0x1838 in Windows 10): the
    /// `gs` base of the system's thread data on this thread.
    pub const UNIX_GS: usize = 0x1900;
}

/// The TEB's size (Windows 10's 0x1838 and ours, rounded up to pages).
const TEB_SIZE: usize = 0x2000;

/// Static TLS slots in each thread's array: one per image with a TLS
/// directory.
const TLS_SLOTS: usize = 64;

/// `PEB::ImageBaseAddress`.
const PEB_IMAGE_BASE: usize = 0x10;

#[derive(Debug, thiserror::Error)]
pub enum ThreadError {
    #[error("this system has no way to move gs: {0}")]
    Gs(String),
    #[error("more than {0} images with static TLS")]
    TlsSlots(usize),
    #[error("{0} arguments, more than the {MAX_ARGS} a call passes")]
    Arguments(usize),
}

// ------------------------------------------------------------------ gs

/// How the title's code finds its thread block at `gs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GsMode {
    /// `gs` never moves; calls each way are plain calls. On Linux `gs` is
    /// the TEB for good (nothing of the system's uses it). On macOS it stays
    /// on the system's thread data (TSD), and the two words of it that Apple
    /// leaves unused for Windows x64 code, slots 6 and 11, hold what that
    /// code reads most: `gs:[0x30]` the TEB, `gs:[0x58]` its TLS array. A
    /// read of another `gs` offset by the title sees the system's data
    /// there (`__chkstk`'s of `gs:[0x10]` sees a small number and probes
    /// nothing, which is harmless).
    Fixed,
    /// `gs` is the whole TEB while the title's code runs, and moves at every
    /// crossing: a system call each way, which takes microseconds under
    /// Rosetta 2. For a title that reads other TEB fields through `gs`.
    /// `LARP_GS=swap` chooses it.
    Swap,
}

/// Whether `gs` moves at crossings ([`GsMode::Swap`]); read by `set_base`.
static SWAP: AtomicBool = AtomicBool::new(false);

/// The process's [`GsMode`]: `LARP_GS=swap` for [`GsMode::Swap`], else
/// [`GsMode::Fixed`]. Chosen once, the first time anything asks.
pub fn gs_mode() -> GsMode {
    static MODE: OnceLock<GsMode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = match std::env::var("LARP_GS").as_deref() {
            Ok("swap") => GsMode::Swap,
            _ => GsMode::Fixed,
        };
        SWAP.store(mode == GsMode::Swap, Ordering::Release);
        mode
    })
}

// ------------------------------------------------------------------ static TLS

/// An image's TLS template: what each thread's copy starts as.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TlsTemplate {
    /// Its address in the image (0 if `len` is 0).
    pub start: usize,
    pub len: usize,
    /// Zeroes after it.
    pub zero_fill: usize,
    pub align: usize,
}

static TEMPLATES: Mutex<Vec<TlsTemplate>> = Mutex::new(Vec::new());
static TEMPLATE_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Registers an image's template; its index is the image's `_tls_index`.
/// Threads give themselves a copy the next time they enter title code.
pub(crate) fn add_tls(template: TlsTemplate) -> Result<u32, ThreadError> {
    let mut templates = TEMPLATES.lock().unwrap_or_else(|e| e.into_inner());
    if templates.len() >= TLS_SLOTS {
        return Err(ThreadError::TlsSlots(TLS_SLOTS));
    }
    templates.push(template);
    TEMPLATE_COUNT.store(templates.len(), Ordering::Release);
    Ok(templates.len() as u32 - 1)
}

// ------------------------------------------------------------------ PEB

/// The process block every TEB points to: zeroes but the main image's base.
fn peb() -> usize {
    static PEB: OnceLock<usize> = OnceLock::new();
    *PEB.get_or_init(|| {
        let layout = Layout::from_size_align(0x1000, 0x1000).expect("PEB layout");
        // SAFETY: a non-zero size. Never freed: TEBs point to it.
        let at = unsafe { alloc_zeroed(layout) };
        assert!(!at.is_null(), "out of memory for the PEB");
        at as usize
    })
}

/// Records the process's main image (an EXE) in the PEB.
pub(crate) fn set_process_image(base: usize) {
    // SAFETY: inside the PEB, which lives for the process.
    unsafe { ((peb() + PEB_IMAGE_BASE) as *mut u64).write(base as u64) };
}

// ------------------------------------------------------------------ TEB

/// A thread's TEB, its TLS array and the TLS blocks it points to.
pub struct Teb {
    block: NonNull<u8>,
    tls: Box<[usize; TLS_SLOTS]>,
    /// Blocks allocated for the TLS array, and their layouts.
    blocks: Vec<(usize, Layout)>,
}

impl Teb {
    fn new() -> Result<Self, ThreadError> {
        let mode = gs_mode();
        if mode == GsMode::Swap {
            os::init_swap()?;
        }
        let layout = Layout::from_size_align(TEB_SIZE, 0x1000).expect("TEB layout");
        // SAFETY: a non-zero size.
        let block = NonNull::new(unsafe { alloc_zeroed(layout) }).expect("out of memory for a TEB");
        let mut teb = Teb {
            block,
            tls: Box::new([0; TLS_SLOTS]),
            blocks: Vec::new(),
        };
        let (low, high) = os::stack();
        teb.set(field::STACK_BASE, high);
        teb.set(field::STACK_LIMIT, low);
        teb.set(field::DEALLOCATION_STACK, low);
        teb.set(field::SELF, teb.address());
        // SAFETY: getpid only reads.
        teb.set(field::PROCESS_ID, unsafe { libc::getpid() } as usize);
        teb.set(field::THREAD_ID, os::thread_id());
        teb.set(field::TLS_POINTER, teb.tls.as_ptr() as usize);
        teb.set(field::PEB, peb());
        match mode {
            GsMode::Swap => teb.set(field::UNIX_GS, os::unix_base()?),
            // SAFETY: this thread's TEB, which outlives what it is fixed
            // for (`Drop` undoes it).
            GsMode::Fixed => unsafe { os::fix(teb.address(), teb.tls.as_ptr() as usize) },
        }
        Ok(teb)
    }

    /// The TEB's address: what the title finds at `gs:[0x30]`.
    pub fn address(&self) -> usize {
        self.block.as_ptr() as usize
    }

    /// The word at `offset` in the TEB.
    pub fn get(&self, offset: usize) -> usize {
        assert!(offset + 8 <= TEB_SIZE);
        // SAFETY: inside the TEB.
        unsafe { (self.block.as_ptr().add(offset) as *const usize).read_unaligned() }
    }

    fn set(&mut self, offset: usize, value: usize) {
        assert!(offset + 8 <= TEB_SIZE);
        // SAFETY: inside the TEB.
        unsafe { (self.block.as_ptr().add(offset) as *mut usize).write_unaligned(value) };
    }

    /// The thread's copy of the static TLS of the image with `index`.
    pub fn tls_block(&self, index: u32) -> Option<usize> {
        self.tls.get(index as usize).copied().filter(|&b| b != 0)
    }

    /// Gives the thread a copy of the static TLS of every image registered
    /// since it last looked.
    fn refresh_tls(&mut self) {
        if TEMPLATE_COUNT.load(Ordering::Acquire) == self.blocks.len() {
            return;
        }
        let templates = TEMPLATES.lock().unwrap_or_else(|e| e.into_inner());
        for (index, t) in templates.iter().enumerate().skip(self.blocks.len()) {
            let size = (t.len + t.zero_fill).max(1);
            let layout = Layout::from_size_align(size, t.align).expect("TLS block layout");
            // SAFETY: a non-zero size.
            let at = unsafe { alloc_zeroed(layout) };
            assert!(!at.is_null(), "out of memory for a TLS block");
            if t.len != 0 {
                // SAFETY: the template lies in a mapped image (checked when it
                // was registered); `at` has room for it.
                unsafe { std::ptr::copy_nonoverlapping(t.start as *const u8, at, t.len) };
            }
            self.tls[index] = at as usize;
            self.blocks.push((at as usize, layout));
        }
    }
}

impl Drop for Teb {
    fn drop(&mut self) {
        if gs_mode() == GsMode::Fixed {
            // SAFETY: dropped on its own thread (a thread local), whose `gs`
            // it was fixed for.
            unsafe { os::unfix() };
        }
        for &(at, layout) in &self.blocks {
            // SAFETY: allocated in `refresh_tls` with this layout.
            unsafe { dealloc(at as *mut u8, layout) };
        }
        let layout = Layout::from_size_align(TEB_SIZE, 0x1000).expect("TEB layout");
        // SAFETY: allocated in `new` with this layout.
        unsafe { dealloc(self.block.as_ptr(), layout) };
    }
}

thread_local! {
    static TEB: RefCell<Option<Teb>> = const { RefCell::new(None) };
}

/// This thread's TEB (made on first use), its static TLS up to date.
pub fn current_teb() -> Result<usize, ThreadError> {
    TEB.with(|t| {
        let mut t = t.borrow_mut();
        let teb = match t.as_mut() {
            Some(teb) => teb,
            None => t.insert(Teb::new()?),
        };
        teb.refresh_tls();
        Ok(teb.address())
    })
}

/// Runs `f` with this thread's TEB, if it has one.
pub fn teb<R>(f: impl FnOnce(&Teb) -> R) -> Option<R> {
    TEB.with(|t| t.borrow().as_ref().map(f))
}

// ------------------------------------------------------------------ calls

/// What `enter` reads and writes: the arguments, how many to pass, and the
/// function's `rax` and `xmm0`.
#[repr(C)]
struct Frame {
    args: [u64; MAX_ARGS],
    count: u64,
    rax: u64,
    xmm0: u64,
}

/// Calls the title's function at `target` on this thread, with `gs` on the
/// thread's TEB while it runs, and returns its `rax`. Each argument goes
/// where the Windows x64 convention puts it: the first four in `rcx`,
/// `rdx`, `r8`, `r9` and (as their bits, for `double`s) `xmm0`-`xmm3`, the
/// rest on the stack. A `double` is passed as `f64::to_bits`.
///
/// # Safety
/// `target` must be a function of the title's that takes these arguments.
pub unsafe fn call(target: usize, args: &[u64]) -> Result<u64, ThreadError> {
    // SAFETY: the caller's.
    unsafe { call_raw(target, args) }.map(|f| f.rax)
}

/// [`call`] for a function that returns a `double` (in `xmm0`).
///
/// # Safety
/// As [`call`].
pub unsafe fn call_f64(target: usize, args: &[u64]) -> Result<f64, ThreadError> {
    // SAFETY: the caller's.
    unsafe { call_raw(target, args) }.map(|f| f64::from_bits(f.xmm0))
}

unsafe fn call_raw(target: usize, args: &[u64]) -> Result<Frame, ThreadError> {
    if args.len() > MAX_ARGS {
        return Err(ThreadError::Arguments(args.len()));
    }
    let teb = current_teb()?;
    let mut frame = Frame {
        args: [0; MAX_ARGS],
        count: args.len().max(4) as u64,
        rax: 0,
        xmm0: 0,
    };
    frame.args[..args.len()].copy_from_slice(args);
    // SAFETY: the TEB is this thread's; the rest is the caller's.
    unsafe { enter(target, &mut frame, teb) };
    Ok(frame)
}

/// Into title code: `gs` to `teb`, `target` called with `frame`'s
/// arguments, `gs` back to the system's (saved in the TEB), results into
/// `frame`.
#[unsafe(naked)]
unsafe extern "win64" fn enter(target: usize, frame: *mut Frame, teb: usize) {
    core::arch::naked_asm!(
        "push rbp",
        "mov rbp, rsp",
        "push rbx",
        "push rsi",
        "push rdi",
        "push r12",
        "push r13",
        // Home space and 12 stack arguments; rsp is 16-byte aligned again.
        "sub rsp, 0x88",
        "mov rbx, rcx",
        "mov rsi, rdx",
        "mov r12, r8",
        "mov rdi, [rsi + {count}]",
        // Arguments 4.. go to [rsp + 0x20 + 8 * (i - 4)], which is [rsp + 8 * i].
        "mov r13, 4",
        "2:",
        "cmp r13, rdi",
        "jae 3f",
        "mov rax, [rsi + r13 * 8]",
        "mov [rsp + r13 * 8], rax",
        "inc r13",
        "jmp 2b",
        "3:",
        "mov rcx, r12",
        "call {set_base}",
        "mov rcx, [rsi]",
        "mov rdx, [rsi + 8]",
        "mov r8, [rsi + 16]",
        "mov r9, [rsi + 24]",
        "movq xmm0, rcx",
        "movq xmm1, rdx",
        "movq xmm2, r8",
        "movq xmm3, r9",
        "call rbx",
        "mov [rsi + {rax}], rax",
        "movq qword ptr [rsi + {xmm0}], xmm0",
        "mov rcx, [r12 + {unix_gs}]",
        "call {set_base}",
        "lea rsp, [rbp - 40]",
        "pop r13",
        "pop r12",
        "pop rdi",
        "pop rsi",
        "pop rbx",
        "pop rbp",
        "ret",
        count = const std::mem::offset_of!(Frame, count),
        rax = const std::mem::offset_of!(Frame, rax),
        xmm0 = const std::mem::offset_of!(Frame, xmm0),
        unix_gs = const field::UNIX_GS,
        set_base = sym os::set_base,
    )
}

/// From title code into a function of ours, whose address is in `r11` (the
/// stubs [`Image::bind`](super::Image::bind) and [`host_function`] make
/// load it): `gs` to the system's, the call with the same arguments (the
/// four in registers, both general and `xmm`, and 12 from the stack), `gs`
/// back to the TEB, `rax` and `xmm0` returned. Every register the Windows
/// convention has a callee keep is kept: only `set_base` and the function
/// run in between, and both keep them.
#[unsafe(naked)]
pub(crate) unsafe extern "win64" fn host_thunk() {
    core::arch::naked_asm!(
        // 0x00 home space, 0x20 12 stack arguments, 0xa0 rcx rdx r8 r9,
        // 0xc0 xmm0-3, 0x100 the target, 0x108 the TEB, 0x110 rax,
        // 0x120 xmm0. 0x138 keeps rsp 16-byte aligned at each call.
        "sub rsp, 0x138",
        "mov [rsp + 0xa0], rcx",
        "mov [rsp + 0xa8], rdx",
        "mov [rsp + 0xb0], r8",
        "mov [rsp + 0xb8], r9",
        "movups [rsp + 0xc0], xmm0",
        "movups [rsp + 0xd0], xmm1",
        "movups [rsp + 0xe0], xmm2",
        "movups [rsp + 0xf0], xmm3",
        "mov [rsp + 0x100], r11",
        "mov rax, qword ptr gs:[{self_}]",
        "mov [rsp + 0x108], rax",
        "mov rcx, [rax + {unix_gs}]",
        "call {set_base}",
        // The caller's stack arguments start at its rsp + 0x28, which is
        // ours + 0x138 + 0x28.
        "mov rax, [rsp + 0x160]",
        "mov [rsp + 0x20], rax",
        "mov rax, [rsp + 0x168]",
        "mov [rsp + 0x28], rax",
        "mov rax, [rsp + 0x170]",
        "mov [rsp + 0x30], rax",
        "mov rax, [rsp + 0x178]",
        "mov [rsp + 0x38], rax",
        "mov rax, [rsp + 0x180]",
        "mov [rsp + 0x40], rax",
        "mov rax, [rsp + 0x188]",
        "mov [rsp + 0x48], rax",
        "mov rax, [rsp + 0x190]",
        "mov [rsp + 0x50], rax",
        "mov rax, [rsp + 0x198]",
        "mov [rsp + 0x58], rax",
        "mov rax, [rsp + 0x1a0]",
        "mov [rsp + 0x60], rax",
        "mov rax, [rsp + 0x1a8]",
        "mov [rsp + 0x68], rax",
        "mov rax, [rsp + 0x1b0]",
        "mov [rsp + 0x70], rax",
        "mov rax, [rsp + 0x1b8]",
        "mov [rsp + 0x78], rax",
        "mov rcx, [rsp + 0xa0]",
        "mov rdx, [rsp + 0xa8]",
        "mov r8, [rsp + 0xb0]",
        "mov r9, [rsp + 0xb8]",
        "movups xmm0, [rsp + 0xc0]",
        "movups xmm1, [rsp + 0xd0]",
        "movups xmm2, [rsp + 0xe0]",
        "movups xmm3, [rsp + 0xf0]",
        "call qword ptr [rsp + 0x100]",
        "mov [rsp + 0x110], rax",
        "movups [rsp + 0x120], xmm0",
        "mov rcx, [rsp + 0x108]",
        "call {set_base}",
        "mov rax, [rsp + 0x110]",
        "movups xmm0, [rsp + 0x120]",
        "add rsp, 0x138",
        "ret",
        self_ = const field::SELF,
        unix_gs = const field::UNIX_GS,
        set_base = sym os::set_base,
    )
}

/// An address the title can call for the function of ours at `f` (an
/// `extern "win64" fn`): `f` itself in [`GsMode::Fixed`], else a stub into
/// the gs thunk (one per function, made on first use). Give the title
/// this, never `f`, wherever it takes a function to call back.
pub fn host_function(f: usize) -> std::io::Result<usize> {
    if gs_mode() == GsMode::Fixed {
        return Ok(f);
    }
    static STUBS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
    let mut stubs = STUBS.lock().unwrap_or_else(|e| e.into_inner());
    let stubs = stubs.get_or_insert_with(HashMap::new);
    if let Some(&at) = stubs.get(&f) {
        return Ok(at);
    }
    let mut bytes = Vec::new();
    code::mov_r11(&mut bytes, f as u64);
    code::jmp_absolute(&mut bytes, host_thunk as *const () as u64);
    let at = code::emit(&bytes)?;
    stubs.insert(f, at);
    Ok(at)
}

// ------------------------------------------------------------------ per system

/// Reads the word at `gs:[offset]`.
#[cfg(target_os = "macos")]
fn gs_word(offset: usize) -> usize {
    let value: usize;
    // SAFETY: reads the system's thread data at a small offset (or, in
    // tests, wherever `gs` points, which the test has set up).
    unsafe {
        core::arch::asm!(
            "mov {v}, qword ptr gs:[{o}]",
            o = in(reg) offset,
            v = out(reg) value,
            options(nostack, readonly, preserves_flags),
        );
    }
    value
}

#[cfg(target_os = "linux")]
mod os {
    use super::ThreadError;

    const ARCH_SET_GS: libc::c_int = 0x1001;
    const ARCH_GET_GS: libc::c_int = 0x1004;

    pub(super) fn init_swap() -> Result<(), ThreadError> {
        Ok(())
    }

    /// [`GsMode::Fixed`](super::GsMode::Fixed): `gs` is the TEB from now on.
    ///
    /// # Safety
    /// `teb` must stay valid until [`unfix`].
    pub(super) unsafe fn fix(teb: usize, _tls: usize) {
        // SAFETY: only this thread's `gs`, which nothing of the system's
        // uses on Linux.
        unsafe { libc::syscall(libc::SYS_arch_prctl, ARCH_SET_GS, teb) };
    }

    /// Undoes [`fix`].
    ///
    /// # Safety
    /// On the thread [`fix`] was for.
    pub(super) unsafe fn unfix() {
        // SAFETY: as in `fix`.
        unsafe { libc::syscall(libc::SYS_arch_prctl, ARCH_SET_GS, 0usize) };
    }

    /// The `gs` base programs run with (0 unless something set it).
    pub(super) fn unix_base() -> Result<usize, ThreadError> {
        let mut base = 0usize;
        // SAFETY: writes the base to `base`.
        let r =
            unsafe { libc::syscall(libc::SYS_arch_prctl, ARCH_GET_GS, &mut base as *mut usize) };
        if r != 0 {
            return Err(ThreadError::Gs(std::io::Error::last_os_error().to_string()));
        }
        Ok(base)
    }

    /// Moves `gs` to `base` in [`GsMode::Swap`](super::GsMode::Swap);
    /// nothing in `Fixed`. Called from `enter` and the gs thunk.
    pub(super) extern "win64" fn set_base(base: usize) {
        if !super::SWAP.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        // SAFETY: only this thread's `gs`, which nothing of the system's
        // uses on Linux.
        unsafe { libc::syscall(libc::SYS_arch_prctl, ARCH_SET_GS, base) };
    }

    /// The bounds of this thread's stack: (lowest, highest) address.
    pub(super) fn stack() -> (usize, usize) {
        let mut attr = std::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
        let (mut addr, mut size) = (std::ptr::null_mut(), 0usize);
        // SAFETY: fills `attr` for this thread, reads it, frees it.
        unsafe {
            if libc::pthread_getattr_np(libc::pthread_self(), attr.as_mut_ptr()) != 0 {
                return (0, 0);
            }
            libc::pthread_attr_getstack(attr.as_ptr(), &mut addr, &mut size);
            libc::pthread_attr_destroy(attr.as_mut_ptr());
        }
        (addr as usize, addr as usize + size)
    }

    pub(super) fn thread_id() -> usize {
        // SAFETY: only reads.
        unsafe { libc::gettid() as usize }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{ThreadError, gs_word};

    /// `_thread_set_tsd_base`: the private call (in libsystem_kernel since
    /// macOS 10.12) that moves `gs`, as Wine uses it.
    static SET_TSD_BASE: AtomicUsize = AtomicUsize::new(0);

    /// TSD slots 6 and 11, which Apple's libpthread leaves unused "to allow
    /// some limited interoperability" with Windows x64 code: its
    /// `gs:[0x30]` (`NtCurrentTeb`) and `gs:[0x58]` (the TLS array).
    const SLOT_TEB: usize = 0x30;
    const SLOT_TLS: usize = 0x58;

    /// [`GsMode::Fixed`](super::GsMode::Fixed): the TEB and its TLS array
    /// into the TSD's slots for Windows code.
    ///
    /// # Safety
    /// Both must stay valid until [`unfix`].
    pub(super) unsafe fn fix(teb: usize, tls: usize) {
        // SAFETY: slots of this thread's TSD that the system leaves to us.
        unsafe {
            write_gs(SLOT_TEB, teb);
            write_gs(SLOT_TLS, tls);
        }
    }

    /// Undoes [`fix`].
    ///
    /// # Safety
    /// On the thread [`fix`] was for.
    pub(super) unsafe fn unfix() {
        // SAFETY: as in `fix`.
        unsafe {
            write_gs(SLOT_TEB, 0);
            write_gs(SLOT_TLS, 0);
        }
    }

    /// Writes the word at `gs:[offset]`.
    unsafe fn write_gs(offset: usize, value: usize) {
        // SAFETY: the caller names a slot of the TSD that is ours to write.
        unsafe {
            core::arch::asm!(
                "mov qword ptr gs:[{o}], {v}",
                o = in(reg) offset,
                v = in(reg) value,
                options(nostack, preserves_flags),
            );
        }
    }

    pub(super) fn init_swap() -> Result<(), ThreadError> {
        static INIT: OnceLock<Result<(), String>> = OnceLock::new();
        INIT.get_or_init(|| {
            // SAFETY: looks up a symbol by name.
            let f = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"_thread_set_tsd_base".as_ptr()) };
            if f.is_null() {
                return Err("_thread_set_tsd_base is not in this macOS".to_owned());
            }
            SET_TSD_BASE.store(f as usize, Ordering::Release);
            Ok(())
        })
        .clone()
        .map_err(ThreadError::Gs)
    }

    /// The `gs` base of this thread's system data (its TSD). The kernel
    /// reports it as the thread's handle; that is checked against what `gs`
    /// reads, and if it fails the TSD is looked for in the thread's
    /// `pthread_t`, whose first TSD slot holds the `pthread_t` itself.
    pub(super) fn unix_base() -> Result<usize, ThreadError> {
        let matches = |base: usize| {
            base != 0
                && (0..4).all(|slot| {
                    // SAFETY: `base` is the kernel's TSD address for this
                    // thread or a word inside its `pthread_t`: mapped either
                    // way, and the first slots of a TSD follow it.
                    unsafe { ((base + slot * 8) as *const usize).read() == gs_word(slot * 8) }
                })
        };
        if let Some(base) = handle().filter(|&b| matches(b)) {
            return Ok(base);
        }
        let this = gs_word(0);
        // SAFETY: `pthread_self` is the thread's own structure, which holds
        // its TSD a little way in.
        let found = (0..0x1000 / 8)
            .map(|i| this + i * 8)
            .find(|&at| unsafe { (at as *const usize).read() } == this && matches(at));
        found.ok_or_else(|| ThreadError::Gs("cannot find this thread's TSD".to_owned()))
    }

    /// `thread_identifier_info::thread_handle`, the thread's TSD base as the
    /// kernel keeps it.
    fn handle() -> Option<usize> {
        #[repr(C)]
        struct IdentifierInfo {
            thread_id: u64,
            thread_handle: u64,
            dispatch_qaddr: u64,
        }
        const THREAD_IDENTIFIER_INFO: libc::c_int = 4;
        unsafe extern "C" {
            fn mach_thread_self() -> u32;
            fn thread_info(
                thread: u32,
                flavor: libc::c_int,
                info: *mut libc::c_int,
                count: *mut u32,
            ) -> libc::c_int;
            fn mach_port_deallocate(task: u32, name: u32) -> libc::c_int;
            static mach_task_self_: u32;
        }
        let mut info = IdentifierInfo {
            thread_id: 0,
            thread_handle: 0,
            dispatch_qaddr: 0,
        };
        let mut count = (size_of::<IdentifierInfo>() / 4) as u32;
        // SAFETY: Mach calls on this thread's own port, which is released
        // after.
        let r = unsafe {
            let port = mach_thread_self();
            let r = thread_info(
                port,
                THREAD_IDENTIFIER_INFO,
                (&mut info as *mut IdentifierInfo).cast(),
                &mut count,
            );
            mach_port_deallocate(mach_task_self_, port);
            r
        };
        (r == 0).then_some(info.thread_handle as usize)
    }

    /// Moves `gs` to `base` in [`GsMode::Swap`](super::GsMode::Swap);
    /// nothing in `Fixed`. Called from `enter` and the gs thunk, so with
    /// `gs` on the TEB at times: it reads no thread data of its own.
    pub(super) extern "win64" fn set_base(base: usize) {
        if !super::SWAP.load(Ordering::Relaxed) {
            return;
        }
        let f = SET_TSD_BASE.load(Ordering::Acquire);
        // SAFETY: `init_swap` found it before any TEB was made; it takes
        // the new base.
        let f: unsafe extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(f) };
        // SAFETY: moves only this thread's `gs`.
        unsafe { f(base as *mut c_void) };
    }

    /// The bounds of this thread's stack: (lowest, highest) address.
    pub(super) fn stack() -> (usize, usize) {
        // SAFETY: only read this thread's structure.
        let (high, size) = unsafe {
            let this = libc::pthread_self();
            (
                libc::pthread_get_stackaddr_np(this) as usize,
                libc::pthread_get_stacksize_np(this),
            )
        };
        (high - size, high)
    }

    pub(super) fn thread_id() -> usize {
        let mut id = 0u64;
        // SAFETY: writes this thread's id to `id`.
        unsafe { libc::pthread_threadid_np(0, &mut id) };
        id as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A title function written here: returns `gs:[0x30]`.
    #[unsafe(naked)]
    extern "win64" fn read_teb_self() -> usize {
        core::arch::naked_asm!("mov rax, qword ptr gs:[0x30]", "ret")
    }

    /// Returns the sum of its 16 arguments, weighted by position.
    #[allow(clippy::too_many_arguments)]
    extern "win64" fn weighted(
        a: u64,
        b: u64,
        c: u64,
        d: u64,
        e: u64,
        f: u64,
        g: u64,
        h: u64,
        i: u64,
        j: u64,
        k: u64,
        l: u64,
        m: u64,
        n: u64,
        o: u64,
        p: u64,
    ) -> u64 {
        [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p]
            .iter()
            .enumerate()
            .map(|(w, v)| (w as u64 + 1) * v)
            .sum()
    }

    #[test]
    fn calls_see_their_teb_at_gs() {
        // SAFETY: takes nothing.
        let seen = unsafe { call(read_teb_self as *const () as usize, &[]) }.unwrap();
        assert_eq!(seen as usize, current_teb().unwrap());
        assert_eq!(teb(|t| t.get(field::SELF)), Some(seen as usize));
        if gs_mode() == GsMode::Swap {
            // gs is back on the system's.
            assert_ne!(os::unix_base().unwrap(), seen as usize);
        }
    }

    #[test]
    fn calls_pass_sixteen_arguments() {
        let args: Vec<u64> = (1..=16).collect();
        // SAFETY: the function takes 16 u64.
        let got = unsafe { call(weighted as *const () as usize, &args) }.unwrap();
        assert_eq!(got, (1..=16u64).map(|v| v * v).sum::<u64>());
        assert!(matches!(
            unsafe { call(0, &[0; 17]) },
            Err(ThreadError::Arguments(17))
        ));
    }

    #[test]
    fn each_thread_has_its_own_teb() {
        let here = current_teb().unwrap();
        let there = std::thread::spawn(|| current_teb().unwrap())
            .join()
            .unwrap();
        assert_ne!(here, there);
        teb(|t| {
            let (base, limit) = (t.get(field::STACK_BASE), t.get(field::STACK_LIMIT));
            let local = 0u8;
            let at = &local as *const u8 as usize;
            assert!(limit < at && at < base, "{limit:#x} < {at:#x} < {base:#x}");
        })
        .unwrap();
    }
}
