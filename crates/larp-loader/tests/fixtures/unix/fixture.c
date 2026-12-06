/*
 * A Windows x64 DLL for the tests of the loader for macOS and Linux
 * (crates/larp-loader/src/unix, tests/unix_loader.rs). Built without a C
 * runtime or Windows SDK by build.sh; the DLL is checked in beside this.
 *
 * What each export exercises:
 *   add, sum10, halve        calls from the host: register, stack and
 *                            floating-point arguments
 *   word                     a table of pointers: base relocations
 *   call_twice, call_sum6,   imports from larphost.dll, bound to host
 *   call_scale               functions through the gs thunk (stack and
 *                            floating-point arguments)
 *   call_missing             an import nobody provides: the stub
 *   apply                    a host function handed to the title as a
 *                            callback
 *   bump                     static TLS (__declspec(thread))
 *   teb_self, deep           the thread block at gs: gs:[0x30], and
 *                            __chkstk reading the stack limit at gs:[0x10]
 *   attaches, tls_callbacks  the entry point and TLS callbacks ran
 */

typedef long long i64;
typedef unsigned long long u64;

#define EXPORT __declspec(dllexport)

__declspec(dllimport) i64 host_twice(i64 x);
__declspec(dllimport) i64 host_sum6(i64 a, i64 b, i64 c, i64 d, i64 e, i64 f);
__declspec(dllimport) double host_scale(double x, i64 k);
__declspec(dllimport) i64 host_missing(i64 x);

/* MSVC's code refers to this whenever it uses floating point. */
int _fltused = 0;

static i64 attach_calls;
static i64 tls_callback_calls;

EXPORT i64 add(i64 a, i64 b) { return a + b; }

EXPORT i64 sum10(i64 a, i64 b, i64 c, i64 d, i64 e, i64 f, i64 g, i64 h, i64 i, i64 j) {
    return a + 2 * b + 3 * c + 4 * d + 5 * e + 6 * f + 7 * g + 8 * h + 9 * i + 10 * j;
}

EXPORT double halve(double x) { return x / 2; }

static const char *const words[] = {"larp", "native"};
EXPORT const char *word(i64 i) { return words[i]; }

EXPORT i64 call_twice(i64 x) { return host_twice(x) + 1; }
EXPORT i64 call_sum6(void) { return host_sum6(1, 2, 3, 4, 5, 6); }
EXPORT double call_scale(double x) { return host_scale(x, 3); }
EXPORT i64 call_missing(void) { return host_missing(7) + 100; }

EXPORT i64 apply(i64 (*f)(i64), i64 x) { return f(x) * 10; }

__declspec(thread) i64 counter = 5;
EXPORT i64 bump(void) { return ++counter; }

EXPORT void *teb_self(void) {
    void *teb;
    __asm__ volatile("movq %%gs:0x30, %0" : "=r"(teb));
    return teb;
}

/* Over a page of locals: the compiler calls __chkstk first. */
EXPORT i64 deep(i64 x) {
    volatile char buf[0x5000];
    buf[0] = (char)x;
    buf[sizeof buf - 1] = 1;
    return buf[0] + buf[sizeof buf - 1];
}

EXPORT i64 attaches(void) { return attach_calls; }
EXPORT i64 tls_callbacks(void) { return tls_callback_calls; }

int __stdcall DllMain(void *instance, unsigned reason, void *reserved) {
    (void)instance;
    (void)reserved;
    if (reason == 1)
        attach_calls++;
    return 1;
}

/* MSVC's __chkstk: probes each page from the stack limit in the thread
 * block (gs:[0x10]) down to the new stack pointer. */
__attribute__((naked)) void __chkstk(void) {
    __asm__ volatile(
        "subq $0x10, %rsp\n"
        "movq %r10, (%rsp)\n"
        "movq %r11, 8(%rsp)\n"
        "xorq %r11, %r11\n"
        "leaq 0x18(%rsp), %r10\n"
        "subq %rax, %r10\n"
        "cmovbq %r11, %r10\n"
        "movq %gs:0x10, %r11\n"
        "cmpq %r11, %r10\n"
        "jae 2f\n"
        "andw $0xf000, %r10w\n"
        "1:\n"
        "leaq -0x1000(%r11), %r11\n"
        "movb $0, (%r11)\n"
        "cmpq %r11, %r10\n"
        "jne 1b\n"
        "2:\n"
        "movq (%rsp), %r10\n"
        "movq 8(%rsp), %r11\n"
        "addq $0x10, %rsp\n"
        "retq\n");
}

/* Static TLS without a C runtime, as the runtime's tlssup.c sets it up:
 * the template runs from _tls_start (.tls, first) to _tls_end (.tls$ZZZ,
 * last), the callbacks from __xl_a to __xl_z, and the linker points the
 * TLS directory at _tls_used. */
static void __stdcall on_tls(void *instance, unsigned reason, void *reserved) {
    (void)instance;
    (void)reserved;
    if (reason == 1)
        tls_callback_calls++;
}

typedef void(__stdcall *tls_callback)(void *, unsigned, void *);

#pragma section(".tls", long, read, write)
#pragma section(".tls$ZZZ", long, read, write)
#pragma section(".CRT$XLA", long, read)
#pragma section(".CRT$XLB", long, read)
#pragma section(".CRT$XLZ", long, read)

__declspec(allocate(".tls")) char _tls_start = 0;
__declspec(allocate(".tls$ZZZ")) char _tls_end = 0;
__declspec(allocate(".CRT$XLA")) const tls_callback __xl_a = 0;
__declspec(allocate(".CRT$XLB")) const tls_callback __xl_b = on_tls;
__declspec(allocate(".CRT$XLZ")) const tls_callback __xl_z = 0;

unsigned _tls_index = 0;

struct tls_directory {
    u64 start, end, index, callbacks;
    unsigned zero_fill, characteristics;
};
const struct tls_directory _tls_used = {
    (u64)&_tls_start, (u64)&_tls_end, (u64)&_tls_index, (u64)(&__xl_a + 1), 0, 0,
};
