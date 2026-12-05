# How Should a Rust Core Talk to a C# Host Over a C ABI?

Research note for [Issue #4: How should a Rust core talk to a C# host over a C ABI?](https://github.com/AntonC9018/FactsLib/issues/4) on the [Wayfinder map](https://github.com/AntonC9018/FactsLib/issues/1).

This note surveys the practical options and runtime constraints for exposing a Rust core to C# (and later other languages) across a C ABI against primary sources, gives small Rust + C# code sketches for the core patterns, and closes with how these constraints should shape FactsLib's API under **ADR 0001** (Rust core behind a C ABI, C# first), **ADR 0002** (business rules in host code), **ADR 0005** (engine plans, host executes), **ADR 0008** (storage behind an abstraction, SQLite first), and **ADR 0009** (staleness derived from persisted state; batch flush).

---

## Summary & Recommendation

1. **API shape:** Keep the C ABI **data-in / data-out and strictly synchronous**. Batch inputs and outputs across the boundary as opaque byte slices (or small `#[repr(C)]` structs) rather than driving execution through fine-grained host callbacks. Implement any optional "run to completion" helper in the **C# wrapper** (looping `PlanFrontier` -> `await hostJob()` -> `FlushBatch`), not inside Rust.
2. **Binding strategy:** Keep the raw C ABI surface tiny (~15–25 `extern "C"` functions over blittable types, opaque handles, and byte slices). Generate a C header with **`cbindgen`** (for future non-C# hosts), and on the C# side either **hand-write `[LibraryImport]` declarations + `SafeHandle` wrappers** or generate raw P/Invokes with **`csbindgen`** and wrap them in a thin, idiomatic C# API. Skip `uniffi-bindgen-cs` (adds a heavy UDL/proc-macro serialization framework and version-pinning tax for a small ABI) and `Interoptopus` (C# is Tier 1, but its C and Python backends are currently suspended as of v0.16).
3. **Storage abstraction (ADR 0008):** Ship the Rust SQLite store behind a direct constructor (`facts_store_open_sqlite`) so the default path makes **zero** reverse-P/Invoke callbacks. Support custom host stores via a narrow, **coarse-grained synchronous C vtable** (`FactsStorageVtable`) with explicit `user_data` context, `[UnmanagedCallersOnly]` function pointers, and strict non-reentrancy.

---

## 1. Binding Generators Compared

| Option | How It Works | Multi-Language Story | C# Output & NativeAOT | Strengths | Drawbacks / Risks |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`csbindgen`** ([Cysharp/csbindgen](https://github.com/Cysharp/csbindgen), v1.9.x) | Parses Rust `extern "C" fn` / `#[repr(C)]` items in `build.rs` and emits raw C# P/Invokes (`NativeMethods.g.cs`). | C# / Unity only (pair with `cbindgen` for C/Python/Go). | Emits `[DllImport]` with `CallingConvention.Cdecl` and `delegate* unmanaged[Cdecl]<...>`. Works with NativeAOT because generated signatures are blittable-only ([issue #118](https://github.com/Cysharp/csbindgen/issues/118)). | Zero runtime overhead; no proc-macro lock-in on your Rust core; keeps you in full control of the C ABI; supports `ByteBuffer`, typed opaque pointers, and optional `[GroupedNativeMethods]` source generator. | Emits low-level `unsafe` P/Invokes (`[DllImport]`, raw pointers) — you still write a safe `SafeHandle`/ergonomic C# wrapper; silently skips ungeneratable signatures unless you inspect `cargo build -vv`. |
| **`Interoptopus`** ([ralfbiedert/interoptopus](https://github.com/ralfbiedert/interoptopus), v0.16.x) | Proc macros (`#[ffi]`, `#[ffi(service)]`) + `RustInventory` registry; backends emit idiomatic bindings, including `Wire<T>` serialization and async services. | C# (`interoptopus_csharp`) is Tier 1; **C (`interoptopus_c`) and Python (`interoptopus_cpython`) backends are currently suspended** (not ported to 0.16; see [README](https://github.com/ralfbiedert/interoptopus) & [interoptopus.rs](https://interoptopus.rs/)). | Emits modern C# using `[LibraryImport]` ([architecture docs](https://interoptopus.rs/architecture)), `IDisposable` services, exceptions, and `Wire<T>` buffers; NativeAOT-friendly. | Very ergonomic C# out of the box; near-zero overhead on blittable calls; supports services, data enums, callbacks, and Tokio async. | Couples your Rust FFI layer to Interoptopus macros and inventory; poor multi-language story right now since C/Python backends are suspended; pre-1.0 churn. |
| **`uniffi-bindgen-cs`** ([NordSecurity/uniffi-bindgen-cs](https://github.com/NordSecurity/uniffi-bindgen-cs), v0.12.1 + `uniffi-rs` v0.32.2) | External C# generator for Mozilla's [UniFFI](https://mozilla.github.io/uniffi-rs/latest/); lowers complex types into serialized `RustBuffer` byte arrays over a generated C FFI scaffolding. | Strongest multi-language story if you want Kotlin, Swift, Python, Ruby, Go, and C# from one definition. | Uses `[LibraryImport]` on `net8.0+` (falls back to `[DllImport]` on older targets; [CHANGELOG](https://github.com/NordSecurity/uniffi-bindgen-cs/blob/main/CHANGELOG.md)). Supports `[ByRef]` `&[u8]` pinning to avoid `RustBuffer` copies. | Generates high-level idiomatic C# classes, enums, exceptions, and async methods automatically. | Heavy abstraction: every non-primitive call pays `RustBuffer` serialization/deserialization; `uniffi-bindgen-cs` is pre-1.0 (`v0.x`) and tightly pinned to exact `uniffi-rs` versions (`v0.12.1+v0.32.2`); does not expose a clean hand-usable C header; async callback interfaces have had recent edge-case bugs ([issue #165](https://github.com/NordSecurity/uniffi-bindgen-cs/issues/165)). |
| **`cbindgen` + hand-written `[LibraryImport]`** ([mozilla/cbindgen](https://github.com/mozilla/cbindgen) + [.NET P/Invoke source gen](https://learn.microsoft.com/en-us/dotnet/standard/native-interop/pinvoke-source-generation)) | `cbindgen` generates `.h` from Rust `extern "C"` items; C# defines `static partial` `[LibraryImport]` methods + `SafeHandle` wrappers by hand. | Best universal C ABI story: every language (C, C++, Python `ctypes`/`cffi`, Go `cgo`, Swift, Zig) consumes a standard `.h`. | First-class .NET 7+/8+ `[LibraryImport]` compile-time source generation + `[assembly: DisableRuntimeMarshalling]` + full NativeAOT and trimming support. | Zero third-party generator risk on the C# side; compile-time diagnostics (`SYSLIB1054`) catch marshalling mistakes; idiomatic `SafeHandle` + `ReadOnlySpan<byte>` directly. | Manual maintenance of C# P/Invoke signatures (must stay in lockstep with Rust, mitigated by keeping the ABI small and running cross-language CI tests). |

### Fit for FactsLib

- FactsLib's ADR 0001 explicitly calls for a **small, data-oriented C ABI** usable from C# first and Rust/other languages later.
- If the C ABI has ~15–25 functions, **`cbindgen` + hand-written `[LibraryImport]`** (or **`cbindgen` + `csbindgen` for raw P/Invokes + thin C# wrapper**) is the sweet spot: zero framework lock-in, full NativeAOT compatibility, standard `.h` header for any future host, and exact control over `SafeHandle`, `ReadOnlySpan<byte>`, and error handling.

---

## 2. Opaque Handles & Lifetime Safety

**Primary sources:** [The Rustonomicon — Representing opaque structs](https://doc.rust-lang.org/nomicon/ffi.html), [.NET `SafeHandle` class](https://learn.microsoft.com/en-us/dotnet/api/system.runtime.interopservices.safehandle?view=net-10.0), [.NET `CriticalHandle` class](https://learn.microsoft.com/en-us/dotnet/api/system.runtime.interopservices.criticalhandle?view=net-10.0).

### Rust side
- Represent engine/store instances as **opaque pointers** (`*mut FactsEngine`), allocated with `Box::into_raw(Box::new(engine))` and freed with `Box::from_raw(ptr)`.
- Do **not** expose internal Rust struct layouts across the ABI. In Rust, an opaque type without `#[repr(C)]` causes `cbindgen` to emit a C forward declaration (`typedef struct FactsEngine FactsEngine;`), giving type-safe opaque pointers instead of untyped `void*`.
- Always check `ptr.is_null()` at every FFI boundary (and make `facts_engine_free(null)` a safe no-op).
- **Important:** Never reconstruct a `Box::from_raw(ptr)` inside a mutating method and re-leak it with `Box::into_raw` unless you guard against panics; instead, borrow via `let engine = unsafe { &mut *ptr };` (or `NonNull::as_mut`), and only call `Box::from_raw` in the `_free` function.

### C# side
- Wrap every native pointer in a subclass of **`SafeHandle`** (not raw `IntPtr` or `T*`, and not `CriticalHandle` unless you manually synchronize disposal).
- Why `SafeHandle` matters (per Microsoft Learn):
  1. **Atomic assignment** into a critical finalizable object prevents leaks on asynchronous exceptions.
  2. **Built-in reference counting** (`DangerousAddRef`/`DangerousRelease`, handled automatically by `[LibraryImport]` when passing a `SafeHandle` parameter) prevents the GC finalizer from freeing the Rust object while a P/Invoke call is still executing on another thread (and prevents handle-recycling races).
  3. **Deterministic cleanup** via `IDisposable` (`using var engine = ...`), with a critical finalizer fallback if a caller forgets to dispose.

### Code sketch: Opaque handle (Rust + C#)

```rust
// Rust: opaque handle lifecycle
pub struct FactsEngine {
    // internal Rust fields (never #[repr(C)])
    _inner: EngineInner,
}

#[unsafe(no_mangle)]
pub extern "C" fn facts_engine_free(engine: *mut FactsEngine) {
    if !engine.is_null() {
        // SAFETY: pointer was created by Box::into_raw in facts_engine_open_*
        // and SafeHandle guarantees single-free after all in-flight calls finish.
        let _ = std::panic::catch_unwind(|| unsafe {
            drop(Box::from_raw(engine));
        });
    }
}
```

```csharp
// C#: SafeHandle wrapper + compile-time [LibraryImport]
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

internal sealed class FactsEngineHandle : SafeHandleZeroOrMinusOneIsInvalid
{
    public FactsEngineHandle() : base(ownsHandle: true) { }

    protected override bool ReleaseHandle()
    {
        NativeMethods.facts_engine_free(handle);
        return true;
    }
}

internal static partial class NativeMethods
{
    [LibraryImport("factslib")]
    internal static partial void facts_engine_free(nint engine);
}
```

---

## 3. Memory Ownership of Byte Buffers & Strings

**Primary sources:** [csbindgen README — String and Array (Span)](https://github.com/Cysharp/csbindgen), [.NET Native interoperability best practices](https://learn.microsoft.com/en-us/dotnet/standard/native-interop/best-practices), [.NET Disabled runtime marshalling](https://learn.microsoft.com/en-us/dotnet/standard/native-interop/disabled-marshalling).

**Golden rule:** Memory allocated by Rust's allocator **must** be freed by Rust; memory allocated by .NET (GC heap or `NativeMemory`) **must** be freed by .NET. Never mix allocators across the boundary.

### Direction 1: C# -> Rust (borrowed input slices — zero copy)
- Pass `ReadOnlySpan<byte>` via `fixed (byte* p = span)` as `(ptr: *const u8, len: usize)` (or `nuint` in C#).
- Rust borrows it for the duration of the call only; if it needs to retain the bytes, it copies them into a Rust `Vec<u8>`.
- **Rust gotcha:** `std::slice::from_raw_parts(ptr, len)` requires `ptr` to be **non-null and aligned even when `len == 0`**, whereas `fixed (byte* p = ReadOnlySpan<byte>.Empty)` yields `null` in C#! Always guard empty slices in Rust:

```rust
#[repr(C)]
#[derive(Copy, Clone)]
pub struct FactsSlice {
    pub ptr: *const u8,
    pub len: usize,
}

impl FactsSlice {
    /// SAFETY: caller guarantees `ptr` is valid for `len` bytes for `'a` when `len > 0`.
    pub unsafe fn as_bytes<'a>(&self) -> &'a [u8] {
        if self.len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
        }
    }
}
```

### Direction 2: Rust -> C# (variable-length outputs)

Three practical ownership patterns exist:

| Pattern | Mechanism | Pros | Cons |
| :--- | :--- | :--- | :--- |
| **A. Rust-owned buffer (`FactsOwnedBytes`)** | Rust returns `{ ptr, len, cap }` (from `Vec<u8>` via `ManuallyDrop`); C# reads `new ReadOnlySpan<byte>(buf.ptr, (int)buf.len)`, copies/deserializes, and calls `facts_bytes_free(buf)` in `finally`. | Single FFI call; works for any dynamic output size; simple and thread-safe. | One Rust heap allocation + one free call per returned payload (negligible when batched). |
| **B. Caller-supplied buffer (two-call sizing)** | C# passes `(out_ptr, out_cap)` (e.g. from `ArrayPool<byte>` or `stackalloc`); Rust writes and returns `written_len`, or returns `ERR_BUFFER_TOO_SMALL` + `required_len`. | Zero Rust heap allocations; C# reuses pooled buffers. | Two FFI calls on overflow; Rust must either recompute or cache the payload between calls. |
| **C. Handle-owned scratch buffer** | Rust stores output inside `FactsEngine` and returns a borrowed `FactsSlice` valid until the next call on that handle. | Zero allocations after warmup; single call. | Footgun with concurrent callers or re-entrancy; subtle lifetime coupling. |

**Recommendation for FactsLib:** Use **Pattern A (`FactsOwnedBytes`)** for all variable-size outputs (frontier plans, drift reports, error messages). Because ADR 0005/0009 batch work per call, one allocation + `facts_bytes_free` per batch is trivial and completely avoids lifetime/re-entrancy bugs.

### Strings: UTF-8 byte slices, never implicit C-string marshalling
- Rust strings are UTF-8 (`&str` / `Vec<u8>`); C# strings are UTF-16 (`string`).
- Do **not** use null-terminated `char*` (`UnmanagedType.LPUTF8Str` / `LPStr`) for fact keys or payloads: keys/payloads are arbitrary bytes or UTF-8 and should carry explicit lengths (`FactsSlice`), avoiding `strlen` scans, interior-NUL failures, and hidden runtime marshalling allocations.
- On the C# side, encode short keys into a `stackalloc byte[...]` or `ArrayPool<byte>` via `Encoding.UTF8.GetBytes`, pass as `FactsSlice`, and decode returned UTF-8 directly from `ReadOnlySpan<byte>` via `Encoding.UTF8.GetString(span)`.

```rust
// Rust: owned byte buffer returned to host
#[repr(C)]
pub struct FactsOwnedBytes {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl FactsOwnedBytes {
    pub fn empty() -> Self {
        Self { ptr: std::ptr::null_mut(), len: 0, cap: 0 }
    }
    pub fn from_vec(v: Vec<u8>) -> Self {
        let mut v = std::mem::ManuallyDrop::new(v);
        Self { ptr: v.as_mut_ptr(), len: v.len(), cap: v.capacity() }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn facts_bytes_free(buf: FactsOwnedBytes) {
    if !buf.ptr.is_null() && buf.cap > 0 {
        // SAFETY: `buf` was created by FactsOwnedBytes::from_vec.
        unsafe { drop(Vec::from_raw_parts(buf.ptr, buf.len, buf.cap)); }
    }
}
```

```csharp
// C#: zero-copy read + guaranteed Rust-side free
[StructLayout(LayoutKind.Sequential)]
internal unsafe struct FactsOwnedBytes
{
    public byte* Ptr;
    public nuint Len;
    public nuint Cap;

    public readonly ReadOnlySpan<byte> AsSpan() =>
        Len == 0 ? ReadOnlySpan<byte>.Empty : new ReadOnlySpan<byte>(Ptr, checked((int)Len));
}
```

---

## 4. Error Reporting & Panic Safety

**Primary sources:** [The Rust Reference — Panic & Unwinding across FFI boundaries](https://doc.rust-lang.org/reference/panic.html), [The Rust Reference — Functions / `extern` unwinding](https://doc.rust-lang.org/reference/items/functions.html), [`std::panic::catch_unwind`](https://doc.rust-lang.org/std/panic/fn.catch_unwind.html), [dotnet/runtime #35017 (Unmanaged Exception Interop on Unix)](https://github.com/dotnet/runtime/issues/35017), [dotnet/runtime #97952 (NativeAOT callback exceptions)](https://github.com/dotnet/runtime/issues/97952).

### Rust -> C#: never unwind across the boundary
- With `extern "C"` (non-unwinding ABI) and `panic = "unwind"`, a Rust panic reaching the FFI boundary **aborts the entire host process** (with unspecified destructor execution). Unwinding a foreign exception across `extern "C"` is **undefined behavior**.
- Even with `extern "C-unwind"`, the Rust Reference explicitly warns that *"an unwind originated from a Rust runtime must either lead to termination of the process or be caught by the same runtime"* — the .NET CLR / NativeAOT runtime cannot safely catch or dispose of a Rust panic payload.
- **Rule:** Wrap every `extern "C"` entry point in `std::panic::catch_unwind` (or use a small helper macro `ffi_try!`), returning a dedicated `FACTS_ERR_PANIC` status code plus the formatted panic message. (Note: `catch_unwind` only catches unwinding panics, so keep the default `panic = "unwind"` in the `cdylib` crate rather than `panic = "abort"` if you want host-recoverable panic reporting.)

### Returning structured errors: out-parameter vs thread-local
- **Out-parameter (`out_err: *mut FactsError`)** (recommended): Every fallible C function returns a `#[repr(i32)]` `FactsStatus` (`Ok = 0`, `InvalidArg`, `Storage`, `Conflict`, `Panic`, ...) and optionally writes a `FactsOwnedBytes` UTF-8 message into `*out_err` when non-null.
  - Thread-safe, async-safe (a C# `await` may resume on a different OS thread!), and re-entrant — no hidden thread-local state to lose or overwrite.
- **Thread-local last error** (`facts_last_error()`): Simpler signatures, but fragile if a C# wrapper forgets to read it before a yield or if a callback overwrites it.

### C# -> Rust (inside callbacks): never throw across native frames
- Allowing a managed `Exception` to escape an `[UnmanagedCallersOnly]` callback into Rust is **not portable**: on Unix and NativeAOT it terminates the process or causes UB, and on Windows SEH unwinding skips Rust `Drop` destructors (which is UB across `extern "C"`).
- **Rule:** Every C# `[UnmanagedCallersOnly]` callback must wrap its body in `try { ... } catch (Exception ex) { ... }` and return an integer error code to Rust. If the host wants to rethrow the original `Exception` after Rust returns, stash `ExceptionDispatchInfo.Capture(ex)` in the callback's context struct (or `[ThreadStatic]`) and call `Throw()` once back in managed code.

```rust
#[repr(i32)]
pub enum FactsStatus {
    Ok = 0,
    InvalidArg = 1,
    Conflict = 2,
    StorageError = 3,
    Panic = 99,
}

#[repr(C)]
pub struct FactsError {
    pub code: FactsStatus,
    pub message: FactsOwnedBytes, // empty on Ok; caller frees via facts_bytes_free
}

fn ffi_boundary(out_err: *mut FactsError, f: impl FnOnce() -> Result<(), (FactsStatus, String)>) -> FactsStatus {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    match outcome {
        Ok(Ok(())) => FactsStatus::Ok,
        Ok(Err((code, msg))) => write_err(out_err, code, msg),
        Err(payload) => {
            let msg = payload.downcast_ref::<&str>().map(|s| (*s).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown Rust panic".into());
            write_err(out_err, FactsStatus::Panic, msg)
        }
    }
}
```

---

## 5. Host Callbacks, Re-Entrancy & Vtables

**Primary sources:** [.NET Native interoperability best practices](https://learn.microsoft.com/en-us/dotnet/standard/native-interop/best-practices), [.NET `UnmanagedCallersOnlyAttribute`](https://learn.microsoft.com/en-us/dotnet/api/system.runtime.interopservices.unmanagedcallersonlyattribute?view=net-10.0), [.NET `SuppressGCTransitionAttribute`](https://learn.microsoft.com/en-us/dotnet/api/system.runtime.interopservices.suppressgctransitionattribute?view=net-10.0), [.NET Native AOT interop — Native exports](https://learn.microsoft.com/en-us/dotnet/core/deploying/native-aot/interop).

### Modern C# callbacks: `delegate* unmanaged[Cdecl]` + `[UnmanagedCallersOnly]`
- Microsoft's best practices explicitly recommend **`delegate* unmanaged[Cdecl]<...>` + static `[UnmanagedCallersOnly]` methods** over `Marshal.GetFunctionPointerForDelegate(Delegate)`:
  - No runtime reverse-P/Invoke stub allocation.
  - No risk of the GC collecting a `Delegate` wrapper while Rust still holds its function pointer (`GC.KeepAlive` trap).
  - Full NativeAOT compatibility.
- **Blittable-only rule:** `[UnmanagedCallersOnly]` methods perform **no marshalling**; all parameters and return types must be blittable (starting in .NET 11, non-blittable signatures like `bool` or `char` fail fast under NativeAOT unless runtime marshalling is disabled).
- **Instance state:** Because `[UnmanagedCallersOnly]` methods must be `static`, pass a `void* user_data` pointer alongside the function pointer(s). In C#, obtain `user_data` via `GCHandle.Alloc(state)` (`GCHandle.ToIntPtr`), recover it with `GCHandle.FromIntPtr(userData).Target`, and free the `GCHandle` in a `drop_ctx(void* user_data)` callback (for stored vtables) or in `finally` (for synchronous call-scoped callbacks).

### Re-entrancy and GC transition hazards
1. **Rust aliasing / deadlock hazard:** If Rust holds `&mut FactsEngine` or a `MutexGuard` when invoking a host callback, and the host callback re-enters `facts_engine_*` on the same handle, Rust either **deadlocks** (`Mutex`) or causes **immediate undefined behavior** (aliasing `&mut`).
   - *Mitigation:* Never invoke host callbacks while holding a mutable borrow or lock over engine state — or better, **avoid callbacks on the main execution path altogether** (data-in / data-out). For a custom storage vtable (ADR 0008), the storage callback must be documented as **strictly non-reentrant** into the `FactsEngine` handle (and Rust can enforce this cheaply with an `AtomicBool` re-entrancy guard returning `FactsStatus::ReentrantCall`).
2. **`[SuppressGCTransition]` hazard:** Per Microsoft Learn, `[SuppressGCTransition]` is **strictly forbidden** on any native function that may take >1 µs, perform I/O (including SQLite), acquire locks, or call back into managed code (reverse P/Invoke). Violating this causes GC starvation or immediate runtime termination. FactsLib should **not** use `[SuppressGCTransition]`.

### Code sketch: Coarse-grained storage vtable (ADR 0008)

```rust
// Rust: optional host-implemented storage vtable (only used if host does not use built-in SQLite)
#[repr(C)]
pub struct FactsStorageVtable {
    pub user_data: *mut std::ffi::c_void,
    pub begin_tx: extern "C" fn(ctx: *mut std::ffi::c_void) -> i32,
    pub commit_tx: extern "C" fn(ctx: *mut std::ffi::c_void) -> i32,
    pub rollback_tx: extern "C" fn(ctx: *mut std::ffi::c_void) -> i32,
    /// Host writes serialized state/query response via the provided sink or allocator.
    pub execute_batch: extern "C" fn(
        ctx: *mut std::ffi::c_void,
        req: FactsSlice,
        out_resp: *mut FactsOwnedBytes,
    ) -> i32,
    pub drop_ctx: extern "C" fn(ctx: *mut std::ffi::c_void),
}
```

```csharp
// C#: static UnmanagedCallersOnly trampoline with try/catch wall
[UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
private static unsafe int ExecuteBatchTrampoline(
    void* ctx, FactsSlice req, FactsOwnedBytes* outResp)
{
    var host = (HostStorageAdapter)GCHandle.FromIntPtr((nint)ctx).Target!;
    try
    {
        var respBytes = host.ExecuteBatch(req.AsSpan());
        // Allocate via a Rust-provided facts_bytes_alloc(len) so Rust owns and frees outResp.
        *outResp = NativeMethods.CopyToRustOwnedBytes(respBytes);
        return 0;
    }
    catch (Exception ex)
    {
        host.LastException = ExceptionDispatchInfo.Capture(ex);
        return (int)FactsStatus.StorageError;
    }
}
```

---

## 6. Async & Threading Across the Boundary

**Primary sources:** [UniFFI Async FFI details](https://mozilla.github.io/uniffi-rs/latest/internals/async-ffi.html), [The Rust Reference — `Send`/`Sync` & FFI](https://doc.rust-lang.org/nomicon/ffi.html).

### Why FactsLib should NOT expose `async` across the C ABI
- Rust `async` (`Future` + Tokio) and .NET `async` (`Task<T>` + ThreadPool) have incompatible executors. Bridging them across a C ABI requires:
  - Embedding a Tokio runtime inside the native library (binary size + background threads).
  - Passing completion callbacks + `TaskCompletionSource<T>` handles + cancellation/drop callbacks across FFI (see UniFFI's 3-extra-argument async callback protocol and the TOCTOU races that had to be fixed in `uniffi-bindgen-cs` — [CHANGELOG](https://github.com/NordSecurity/uniffi-bindgen-cs/blob/main/CHANGELOG.md)).
- Under **ADR 0005** and **ADR 0008**, the Rust core does **no** slow I/O, **no** network calls, and **no** host job execution — only in-memory graph planning and fast local SQLite transactions.
- Therefore:
  - **Keep the C ABI 100% synchronous.**
  - C# hosts execute slow jobs (OCR, PDF, ZIP, HTTP) with native C# `async`/`await` **between** synchronous FFI calls (`PlanFrontier` -> `await RunJobAsync(...)` -> `FlushBatch`).
  - If a UI host wants even a SQLite flush off the UI thread, C# simply calls `await Task.Run(() => engine.Flush(...))`.

### Threading & `Send`/`Sync` rules
- In C#, an `async` method commonly resumes on a **different OS thread** after `await`. Thus, a `FactsEngineHandle` created on Thread A will routinely be called from Thread B and disposed on Thread C.
- **Rust requirement:** The type behind `*mut FactsEngine` **must be `Send`** (and if SQLite is inside it, note that `rusqlite::Connection` is `Send` but `!Sync` — wrapping engine state in a `Mutex<EngineInner>` makes `*mut FactsEngine` both `Send` and `Sync` and safely guards against accidental concurrent calls from C#, while keeping v1's "one writer per scope" invariant from ADR 0005).
- Never store per-call state in OS thread-local storage (`thread_local!`) across FFI calls.

---

## 7. NativeAOT, `[LibraryImport]`, and NuGet Packaging

**Primary sources:** [P/Invoke source generation (`[LibraryImport]`)](https://learn.microsoft.com/en-us/dotnet/standard/native-interop/pinvoke-source-generation), [Disabled runtime marshalling](https://learn.microsoft.com/en-us/dotnet/standard/native-interop/disabled-marshalling), [Native code interop with Native AOT](https://learn.microsoft.com/en-us/dotnet/core/deploying/native-aot/interop), [Including native libraries in .NET packages (NuGet)](https://learn.microsoft.com/en-us/nuget/create-packages/native-files-in-net-packages), [.NET RID Catalog](https://learn.microsoft.com/en-us/dotnet/core/rid-catalog), [Native library loading (`NativeLibrary.SetDllImportResolver`)](https://learn.microsoft.com/en-us/dotnet/standard/native-interop/native-library-loading).

### `[LibraryImport]` + `[assembly: DisableRuntimeMarshalling]`
- Prefer **`[LibraryImport]`** (.NET 7+) over `[DllImport]`: it generates marshalling stubs at compile time (no runtime IL emit), making it fully compatible with **NativeAOT** and **IL trimming**, and easier to debug.
- Adding `[assembly: DisableRuntimeMarshalling]` to the low-level interop assembly enforces at compile/load time that every P/Invoke and `delegate* unmanaged` signature uses strictly blittable unmanaged types (preventing accidental runtime marshalling or `bool` 4-byte Win32 `BOOL` surprises).

### Dynamic vs. Static Linking under NativeAOT
- **Dynamic linking (`crate-type = ["cdylib"]`)** — recommended default:
  - Produces `factslib.dll` (Windows), `libfactslib.so` (Linux), `libfactslib.dylib` (macOS).
  - Works identically in JIT `.NET` and `PublishAot=true` NativeAOT deployments; `.NET` resolves the library name `"factslib"` automatically across OS prefixes/extensions (`lib*.so`, `lib*.dylib`, `*.dll`).
- **Static linking (`crate-type = ["staticlib"]`)** — optional later optimization for single-file NativeAOT apps:
  - Supported by NativeAOT via `<DirectPInvoke Include="factslib" />` and `<NativeLibrary Include="libfactslib.a" />` (`.lib` on Windows).
  - Caveats from Microsoft Learn: `<DirectPInvoke>` bypasses `NativeLibrary.SetDllImportResolver` and `DefaultDllImportSearchPathsAttribute`, and the consumer must also link all transitive system libraries required by Rust's `std` / SQLite (`ws2_32`, `bcrypt`, `ntdll`, `userenv` on Windows; `pthread`, `dl`, `m` on Linux).

### NuGet Package Layout (Portable RIDs)
Per Microsoft's NuGet native packaging specification (and .NET 8+'s portable RID graph):

```text
FactsLib.nupkg
├── lib/net8.0/FactsLib.dll                       # Managed AnyCPU binding
└── runtimes/
    ├── win-x64/native/factslib.dll
    ├── win-arm64/native/factslib.dll
    ├── linux-x64/native/libfactslib.so           # Built against low glibc floor (e.g. cargo-zigbuild)
    ├── linux-arm64/native/libfactslib.so
    ├── osx-arm64/native/libfactslib.dylib
    └── osx-x64/native/libfactslib.dylib
```

- Use **portable RIDs** (`win-x64`, `linux-x64`, `osx-arm64`, etc.), never distro/version-specific RIDs (`ubuntu.22.04-x64`), which .NET 8+ ignores by default (`NETSDK1206`).
- When consumed via NuGet (`PackageReference`), the .NET SDK writes `{app}.deps.json` and automatically probes `runtimes/{rid}/native/` — no custom resolver is needed.
- For **local development** (project references without NuGet packing), either copy the Cargo build artifact via an MSBuild target or register a single `NativeLibrary.SetDllImportResolver` in the binding assembly's module initializer to probe `runtimes/{rid}/native/` or `target/debug/`.
- If native binaries grow large across 6+ RIDs, split into a meta-package `FactsLib` + per-RID runtime packages (`FactsLib.runtime.win-x64`, etc.), matching the pattern used by `SQLitePCLRaw` and `SkiaSharp`.

---

## 8. How These Constraints Should Shape FactsLib's API

Putting the C ABI constraints alongside ADRs 0001–0009 yields clear architectural guardrails:

1. **Data-in / data-out beats callback-heavy (reinforces ADR 0005):**
   - Every reverse-P/Invoke callback pays GC-mode transitions, `try/catch` walls, `GCHandle` indirection, and re-entrancy risk.
   - Instead, model engine interactions as **coarse-grained value exchanges**:
     - Host -> Engine: *"Here is a batch of observed input facts / completed job results + their recorded dependency observations (encoded as a byte slice)."*
     - Engine -> Host: *"Here is the current frontier + potentially affected set + drift records (encoded as a byte slice)."*
   - Using a simple, language-agnostic binary codec (e.g., deterministic length-prefixed framing, CBOR, or MessagePack — never CLR serialization or `System.HashCode`) keeps the C ABI to ~15 functions and lets every future host (Rust, Python, Go) reuse the exact same contract.

2. **Two-tier storage (ADR 0008):**
   - **Default path:** `facts_engine_open_sqlite(path, ...)` keeps SQLite inside Rust (`rusqlite` / bundled `libsqlite3`), so graph traversal, verifying-trace checks, and atomic flushes never cross the C ABI.
   - **Custom store path:** `facts_engine_open_custom(vtable, ...)` accepts a coarse-grained synchronous `FactsStorageVtable` (transaction + batched read/write), avoiding per-row callback chatter.

3. **Keep "run to completion" helpers in the host binding, not Rust:**
   - The Wayfinder map mentions an optional in-process "run to completion" helper that does not marshal payloads.
   - Implementing that loop in **C#** (calling `engine.NextFrontier()`, running C# delegates / `async` jobs with zero payload marshalling across FFI, and calling `engine.Flush(batch)`) gives C# users full `async`/`await`, `CancellationToken`, and native exception propagation without ever invoking host job callbacks from Rust.

### Sketch of the Resulting C ABI Surface

```rust
// Core lifecycle
pub extern "C" fn facts_engine_open_sqlite(
    db_path: FactsSlice,
    out_engine: *mut *mut FactsEngine,
    out_err: *mut FactsError,
) -> FactsStatus;

pub extern "C" fn facts_engine_free(engine: *mut FactsEngine);
pub extern "C" fn facts_bytes_free(buf: FactsOwnedBytes);

// Data-in / data-out operations (synchronous, batched, byte-encoded)
pub extern "C" fn facts_submit_inputs(
    engine: *mut FactsEngine,
    scope: FactsSlice,
    inputs_encoded: FactsSlice,
    out_err: *mut FactsError,
) -> FactsStatus;

pub extern "C" fn facts_plan_frontier(
    engine: *mut FactsEngine,
    scope: FactsSlice,
    out_plan_encoded: *mut FactsOwnedBytes,
    out_err: *mut FactsError,
) -> FactsStatus;

pub extern "C" fn facts_flush_results(
    engine: *mut FactsEngine,
    scope: FactsSlice,
    results_encoded: FactsSlice,
    out_report_encoded: *mut FactsOwnedBytes,
    out_err: *mut FactsError,
) -> FactsStatus;
```

```csharp
// Ergonomic C# host wrapper: async loop stays 100% in C#, zero payload marshalling
public async Task RunToCompletionAsync(
    string scope,
    Func<FrontierJob, CancellationToken, ValueTask<JobResult>> executeJob,
    CancellationToken ct = default)
{
    while (true)
    {
        var plan = PlanFrontier(scope); // single sync FFI call -> FactsOwnedBytes -> freed immediately
        if (plan.Frontier.Count == 0)
            break;

        var results = new List<JobResult>(plan.Frontier.Count);
        foreach (var job in plan.Frontier)
        {
            ct.ThrowIfCancellationRequested();
            results.Add(await executeJob(job, ct)); // native C# async, normal exceptions, no FFI callbacks
        }

        FlushResults(scope, results); // single sync FFI call, atomic persisted flush
    }
}
```
