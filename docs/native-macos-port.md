# The native macOS port

To play on a Mac today, use [macos.md](macos.md). That route runs `larp.exe` under Wine with D3DMetal.

This page is about the other route: larp as a Mac program of its own, with no Wine in between. It covers:
- how the native port is built;
- what is done;
- what is left, in the order it will be done;
- what could stop it.

> [!IMPORTANT]
> **Nothing is playable this way yet, and won't be for a long time.** The first step is done: a loader that runs Windows x86-64 code inside a Mac process. Most of the work is still ahead, above all the graphics. That work is measured in months.

---

## Why it is a large job

larp runs the title's own x86-64 machine code inside its process. Around that code it supplies the console's system libraries itself (`larp-hle`), and draws the console's graphics through Direct3D 12 (`larp-gpu`). On Windows, the operating system does much of the remaining work: it loads the image, sets up threads, dispatches exceptions and provides D3D12. Under Wine, Wine does that work.

A native Mac build has to do that work itself. Counted when this port started:

| | |
|---|---|
| Source files that use a Windows interface | 151 of 283 (144,236 of 221,438 lines) |
| `larp-gpu`, the D3D12 renderer | about 114,000 lines, 296 D3D12 calls |
| Distinct `windows-sys` functions called | 85 |
| Functions larp registers for the title to import (`hle_export!`) | about 140; `larp-hle` has 364 `extern "system"` functions in all |

---

## The design

### One x86-64 process, under Rosetta 2

The title's code is x86-64, and it runs inside larp's process. So the process itself must be x86-64: the target is `x86_64-apple-darwin`.

On Apple silicon, Rosetta 2 translates the whole process, larp and the title together. On an Intel Mac it runs as it is. An arm64 build of larp could not call x86-64 code in the same process.

Rosetta 2 translates AVX2 from macOS 15. The title needs AVX2, so macOS 15 is the floor. Rosetta only reports AVX to programs that check for it when `ROSETTA_ADVERTISE_AVX=1` is set.

### Loading the image: `larp-loader/src/unix` (done)

On Windows, larp patches the title's image into a DLL and lets Windows map it (`LoadLibraryExW`). macOS knows nothing of PE images, so the new loader in [`crates/larp-loader/src/unix`](../crates/larp-loader/src/unix) does the Windows loader's work itself:

1. **Map.** It reserves the image's size, at its preferred base if that range is free, and copies the headers and sections in.
2. **Relocate.** It applies the base relocations when the image landed somewhere else.
3. **TLS.** It gives the image's static TLS an index and writes it to the image's `_tls_index`.
4. **Bind.** It binds every import through the same `ImportResolver` the Windows loader uses. Imports that nobody provides get a stub that counts and logs each call.
5. **Protect.** It sets each section's pages to read, write or execute as its flags say.
6. **Run.** It runs the TLS callbacks and `DllMain`, and can call any of the title's functions on the calling thread.

### The thread block and `gs` (done)

Windows x64 code finds its thread's data through the `gs` register:

| Address | What it holds |
|---|---|
| `gs:[0x30]` | The thread block (TEB) itself |
| `gs:[0x58]` | The TLS array |
| `gs:[0x10]` | The stack limit that `__chkstk` reads |

macOS uses `gs` for its own per-thread data (its *TSD*), and has no public way to move it. The loader has two ways round this (`unix::GsMode`):

- **Fixed (the default).** `gs` never moves. Apple's libpthread leaves two TSD slots, 6 and 11, unused "to allow some limited interoperability" with Windows x64 code. Those are exactly `gs:[0x30]` and `gs:[0x58]`. Each thread's TEB address and TLS array go there once, when the thread first enters title code. After that, calls in both directions are plain calls.

  The limit: any other `gs` read by the title sees macOS's own data. For `__chkstk`'s read of `gs:[0x10]` this is harmless: the value is a small number, so it probes nothing. Old Wine versions on macOS worked the same way.
- **Swap (`LARP_GS=swap`).** `gs` is the whole TEB while title code runs. As Wine has done since 2025, it moves at every crossing between Windows code and Unix code, with the private `_thread_set_tsd_base()` call (in macOS since 10.12). This is exact for every TEB field, but each move is a system call. Two crossings do the moving, both written in assembly:
  - **Into the title's code.** `unix::call` moves `gs` to the thread's TEB, calls the function with the Windows x64 convention (four register arguments, both general and `xmm`, then the stack), and moves `gs` back.
  - **Into larp's code.** Each import of a larp function is a small stub that jumps to the *gs thunk*. The thunk moves `gs` to macOS's data, calls the function with the same arguments (up to 16), and moves `gs` back to the TEB. Callbacks handed to the title (`unix::host_function`) go through it too.

What a crossing costs, measured by the `crossing_cost` benchmark on GitHub's Macs (a debug build):

| | Into the title and back | Plus one call from the title into larp |
|---|---|---|
| **Fixed**, Apple silicon (Rosetta 2) | 0.27 µs | **+0.009 µs** |
| Swap, Apple silicon (Rosetta 2) | 13.7–14.7 µs | +12.6–17.7 µs |
| **Fixed**, Intel Mac | 0.23 µs | ~0 |
| Swap, Intel Mac | 1.0–1.2 µs | +0.8 µs |

The title calls larp thousands of times a frame. Under Rosetta 2, swapping costs 6 µs or more per system call, which would make the game unplayable. Fixed mode costs almost nothing, which is why it is the default. (The 0.2 µs into the title is larp's own wrapper in a debug build, not `gs`.)

Linux leaves `gs` free. There, `gs` is simply the TEB (set with `arch_prctl`), for good in fixed mode or between swaps in swap mode. The tests run both modes, which is how this code is tested away from a Mac.

Each thread gets its TEB when it first enters title code. The TEB holds:
- the thread's real stack bounds;
- its own copy of every image's static TLS;
- a process block (PEB) naming the main image.

**Tested** on a real Windows x64 DLL, built with clang and lld-link from [`tests/fixtures/unix/fixture.c`](../crates/larp-loader/tests/fixtures/unix/fixture.c). The tests cover:
- calls in both directions with register, stack and floating-point arguments;
- relocation;
- imports, including missing ones;
- callbacks;
- per-thread static TLS;
- `gs:[0x30]`, and `__chkstk` reading `gs:[0x10]`;
- TLS callbacks and `DllMain`;
- page protections.

They run on Linux, and in the [Native macOS workflow](../.github/workflows/native-macos.yml) on an Apple silicon Mac under Rosetta 2 and on an Intel Mac, in both `gs` modes. They pass on both Macs.

### The console's libraries: `larp-hle` (next)

- **Calling convention.** The title calls larp's functions with the Windows x64 convention. On Windows, Rust's `extern "system"` *is* that convention. On macOS it means the Unix one, so every exported function must say `extern "win64"`. On Windows the two are identical, so Windows builds are unaffected. Callbacks that larp passes to Windows itself must keep `extern "system"`, because the `windows-sys` types name it.
- **Windows calls inside `larp-hle`.** Each of the 85 `windows-sys` functions needs a Unix version:

  | Windows | Unix version |
  |---|---|
  | `VirtualAlloc` and placeholders | `mmap` |
  | `CreateThread` | `pthread`, plus a TEB, plus TLS callbacks with `DLL_THREAD_ATTACH` |
  | Events, waits, critical sections | Futex-style waits (`os_sync_wait_on_address`) |
  | Files | `std::fs`, with the title's paths mapped |
  | `QueryPerformanceCounter` | `mach_absolute_time` |

  The Windows code stays as it is, behind `cfg(windows)`.
- **First goal.** `larp run` on macOS binds the real title and reports which imports are covered. Running it then gets as far as the first graphics call.

### Exceptions (after that)

The title uses structured exceptions: C++ `throw`, `__try`, and faults it expects to catch. On Windows the kernel dispatches them using the image's unwind tables (`.pdata` and `.xdata`). Natively, larp must:

1. catch the signals (`SIGSEGV`, `SIGBUS`, `SIGILL`, `SIGFPE`);
2. first, move `gs` back to macOS's data. A signal can arrive while the title's code runs with `gs` on its TEB. Wine also notes that Rosetta 2 reports a `gs` base of 0 in the signal's thread state;
3. build an `EXCEPTION_RECORD` and `CONTEXT`;
4. walk the image's unwind tables, as `RtlVirtualUnwind` and `RtlDispatchException` do, so that the title's own handlers (its CRT's `__CxxFrameHandler`) run;
5. send `RaiseException` from `larp-hle` the same way.

The emulation of console-only instructions in `console_insn.rs` moves to the `SIGILL` handler. It covers `clzero`, `rdpru`, `monitorx`/`mwaitx`, SSE4a's `extrq`/`insertq`, `rdpid` and `clwb`. Its decoding is already platform-independent. Rosetta 2 does not translate some of these.

### The window, input and sound

- **Window:** a Cocoa window with a `CAMetalLayer`.
- **Input:** controllers through Apple's GameController framework; keyboard and mouse from AppKit events (`NSEvent`).
- **Sound:** Core Audio in place of WASAPI and XAudio2.

### Graphics: a Metal renderer

This is most of the work. `larp-gpu` drives D3D12. The shaders larp translates are DXIL (shader model 6.6) and use:
- bindless heaps;
- wave operations;
- mesh shaders;
- enhanced barriers.

The options:

1. **A Metal back end for the parts of D3D12 that `larp-gpu` uses**, with Apple's **Metal Shader Converter** to turn larp's DXIL into Metal libraries. The converter is free and designed for exactly this kind of D3D12-era shader: bindless resources through argument buffers, wave operations and mesh shaders. *Chosen.*

   The first step does not change behaviour: put a thin interface between `larp-gpu` and D3D12, with D3D12 as its first implementation. Metal is then a second implementation.
2. **Native D3DMetal.** Not possible: D3DMetal is a Wine component and has no API for a Mac program to call.
3. **vkd3d-proton over MoltenVK**, with shaders going DXIL → SPIR-V → MSL. This needs Vulkan features that MoltenVK only partly offers, and puts three translation layers between larp and the GPU. Kept as a fallback.

### Packaging

The result is a `Larp.app` holding the x86-64 binary, signed ad hoc. The loader writes code at run time (the import stubs) and maps the title's code itself. So the app must run without the hardened runtime, or with the entitlements that allow such memory (`com.apple.security.cs.allow-unsigned-executable-memory`).

---

## Milestones

| | Milestone | State |
|---|---|---|
| 1 | Platform-independent crates build for macOS; the loader maps, relocates, binds and runs Windows x64 code with its thread block at `gs`; CI runs it on Apple silicon (Rosetta 2) and on Intel | **Done** |
| 2 | Scan the title's code for every `gs`-relative access, to know whether fixed `gs` is enough or which accesses to rewrite. Make the HLE functions `extern "win64"`. `larp-hle` builds for macOS. `larp run` on macOS binds the real title and reports coverage | Next (what a `gs` swap costs is measured: see above) |
| 3 | Threads, synchronisation, memory, files and time on macOS; the title's start-up runs until its first graphics call | |
| 4 | Exceptions: signals to SEH, unwinding through `.pdata`, console-instruction emulation in the `SIGILL` handler | |
| 5 | Window, input and sound | |
| 6 | The Metal renderer and shaders through Metal Shader Converter; the first frame | |
| 7 | Speed, `Larp.app`, documentation for players | |

---

## Risks

- **`gs` offsets beyond the two reserved slots.** Fixed `gs` covers `gs:[0x30]` and `gs:[0x58]`. If the title reads other TEB fields through `gs` directly, those reads see macOS's data. Examples are `gs:[0x60]` (the PEB) and `gs:[0x68]` (the last error). Milestone 2 scans the title for every such access. There are three possible outcomes: none, so fixed is enough; a few, which can be rewritten when the image is loaded; or many, which forces swap mode and its cost (about 6 µs per crossing under Rosetta 2).
- **Private interfaces.** Swap mode depends on `_thread_set_tsd_base`, which is not public. Fixed mode depends on Apple keeping TSD slots 6 and 11 unused, which libpthread's source promises but no public header does. Wine has relied on both, which makes a silent change by Apple less likely, but it is possible.
- **Rosetta 2's limits.**
  - The title is built for a Zen 2 CPU; instructions Rosetta does not translate must be emulated (see Exceptions).
  - AVX2 needs macOS 15.
  - Rosetta 2's handling of `gs` in signal thread state needs care, as Wine found.
- **The low 4 GB.** An x86-64 Mac process has nothing usable below 4 GB (`__PAGEZERO`). Images and allocations the title wants there must go elsewhere. That includes Windows' shared user data page at `0x7ffe0000`, if the title reads it directly. Wine's preloader reserves that range differently, and larp could link with a smaller page zero.
- **Graphics.**
  - Metal differs from D3D12 in places `larp-gpu` relies on: resource state, heaps, queries.
  - Metal Shader Converter has limits of its own.
  - Apple GPUs differ from the console's in memory and bandwidth.
- **Testing.** No Mac was available while writing this. GitHub's macOS runners run the tests that need no GPU. Graphics, input and sound can only be tried on a real Mac, by someone with one.

---

## Trying what exists

On a Mac (Apple silicon needs Rosetta 2: `softwareupdate --install-rosetta`):

```bash
rustup target add x86_64-apple-darwin
```

```bash
cargo test --target x86_64-apple-darwin -p larp-loader
```

`tests/unix_loader.rs` loads the fixture DLL and runs its code natively. To rebuild the DLL after changing `fixture.c`, run [`build.sh`](../crates/larp-loader/tests/fixtures/unix/build.sh); it needs clang, `llvm-dlltool` and `lld-link`, but no Windows SDK.
