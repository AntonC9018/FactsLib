# Rust core: crates, header, layout, guardrails, style, model testing, learning

Date 2026-12-19. "RAN" = I executed it here (cargo/rustc 1.99; clippy 1.95 from nixpkgs, since the
local toolchain has no clippy). "READ" = taken from a primary source only. The SQLite spike
is in [sqlite-spike](sqlite-spike); the other scratch code was not kept.

## 1. Crates

Versions from the crates.io API (https://crates.io/api/v1/crates/NAME) on 2026-12-19; last commit
dates from the GitHub API.

| Crate | Version | State |
|---|---|---|
| rusqlite | 0.44.0 (2026-12-10) | very active; bundles SQLite 3.55.0 |
| libsqlite3-sys | 0.41.0 | same repo and release train |
| blake3 | 1.8.9 (2026-12-01) | maintained by the BLAKE3 team |
| cbindgen | 0.29.4 (2026-06-09) | Mozilla; last commit 2026-08 |
| thiserror | 2.0.21 | dtolnay, active |
| proptest / proptest-state-machine | 1.12.0 / 0.9.0 (2026-10-10) | active |
| cargo-fuzz | 0.13.2 | active, needs nightly |
| cargo-nextest | 0.9.154 (2026-12-14) | very active |
| cargo-mutants | 27.1.0 | active |
| cargo-deny / cargo-audit | 0.22.3 / 0.23.0 | active |
| cargo-llvm-cov | 0.9.4 | active |
| slotmap | 1.1.1 (2025-12) | stable, tiny |
| fail (failpoints) | 0.5.1 (2022) | unmaintained, skip |
| fd-lock | 4.0.4 (2025-03) | not needed |

**rusqlite since 0.35.0 (READ https://github.com/rusqlite/rusqlite/releases):**

- Bundled SQLite went 3.49.1 to 3.55.0; irrelevant, since we compile our own `sqlite3.c`.
- 0.41 raised the minimum SQLite to 3.45.3 (PR #1894) and moved to edition 2024; 0.44 needs rustc
  1.89 (https://raw.githubusercontent.com/rusqlite/rusqlite/v0.44.0/Cargo.toml).
- 0.44 fixes two `loadable_extension` bugs (#2013 bindings, #2014 FFI-unsafe return type of
  `rusqlite_extension_init2`). `loadable_extension` still conflicts with `preupdate_hook`/`session`.

**SURPRISE, RAN: the host SQLite floor moved.** I ported the spike to 0.44.0 (`spike/`).

- With `rusqlite/modern_sqlite` the compile-time version is 3.55.0 (the spike's test failed:
  `compile_time: 3055000`). It was 3.49.1 under 0.35. A .NET host shipping 3.49.1 would be rejected.
- Without `modern_sqlite` the floor is 3.45.3 (`bindgen_3.45.3_ext.rs`); it was 3.14.0. The
  bundled-mode test passes either way.
- Recommendation: leave `modern_sqlite` off, pin `rusqlite = "=0.44.x"`, and test that a faked
  `libversion_number` of 3.45.2 gives a clean error. The floor will move again.
- The spike's `build.rs` scans `~/.cargo/registry` for `sqlite3.c`; vendor a pinned amalgamation
  instead. Edition 2024 needs `#[unsafe(no_mangle)]` and `unsafe extern` blocks
  (https://doc.rust-lang.org/reference/items/external-blocks.html); the spike is edition 2021.

**File locks: use `std`.** `File::lock`/`try_lock`/`unlock` are stable since 1.89
(https://doc.rust-lang.org/std/fs/struct.File.html); `flock`/`LockFileEx`, released on close, "may
be advisory or mandatory", silent on network filesystems. RAN `lk/t.rs`: a second handle got
`WouldBlock`. No `fs4` or `fd-lock`.

**Handles.** slotmap 1.1.1 has `KeyData::as_ffi`/`from_ffi` (https://docs.rs/slotmap/1.1.1/slotmap/).
RAN `sm/`: first key `0x100000001`, a stale key after slot reuse gives `None`, raw `0` gives `None`.
Use it behind a small `Handles<T>` wrapper; hand-written generation and zero-id edge cases are
where agents slip.

**Fault injection.** `fail` is dead. Hand-write `FaultyStorage<S>` failing on the Nth call (ADR
0024). SQLite does the same with OOM and I/O-error injection
(https://www.sqlite.org/testing.html).

**Depend on:** rusqlite, blake3 (feature `pure` avoids its asm/C build;
https://github.com/BLAKE3-team/BLAKE3/blob/1.8.9/Cargo.toml), slotmap, thiserror (optional),
proptest + proptest-state-machine (dev). **Hand-write:** handle wrapper, fault injection, error-code
mapping. Tools only: cbindgen, nextest, cargo-fuzz, cargo-mutants, cargo-deny, cargo-llvm-cov.

## 2. cbindgen and facts.h

RAN `cb/` (cbindgen 0.29.4).

- It handles the facts.h shapes. `#[repr(C)] struct FactsEngine { id: u64 }` with `style = "type"`
  gives `typedef struct { uint64_t id; } FactsEngine;`; opaque structs become
  `typedef struct FactsError FactsError;`; `#[repr(u32)]` enums become C enums; `pub const` becomes
  `#define`; `///` docs are copied; callbacks and out-pointers work.
- Losses: prose and section comments, the `u` suffix on constants, source order of types (they come
  in dependency order; `sort_by = "None"` keeps function order only), and structs no function
  references (list them in `[export] include`).
- `cbindgen --verify -o facts.h` exits non-zero when the file differs ("ERROR: Bindings changed").
- It does not expand macros (docs, READ: https://github.com/mozilla/cbindgen/blob/master/docs.md),
  so no `extern "C"` functions from `macro_rules!`.

**Recommendation: Rust is the source; generate and commit the header; run `--verify` in CI.** The
header is the owner's review surface, and every ABI change then appears as a header diff. A
hand-written header "checked against" Rust has no cheap tool (it needs bindgen and libclang).
Also compile the header as C11 and C++ in CI, and add a C# test comparing P/Invoke names with
`nm -D` (untested).

## 3. Workspace layout and `unsafe`

Three product crates plus tests; more crates mean more boundaries to leak through.

```
crates/facts-core    #![forbid(unsafe_code)]  engine, Storage trait, hashing, in-memory storage
crates/facts-sqlite  #![forbid(unsafe_code)]  SQLite Storage using rusqlite (safe API)
crates/facts-ffi     unsafe allowed, cdylib: C ABI, handles, catch_unwind, SQLite init, sqlite3.c
crates/facts-tests   dev only: model, property tests, fault storage, corruption tests
fuzz/                cargo-fuzz targets (own workspace, nightly)
```

- `forbid(unsafe_code)` cannot be re-allowed below it. Set it in each of the two crate roots, not
  workspace-wide, so `facts-ffi` can opt out.
- rusqlite needs `unsafe` only in `facts-ffi` (READ spike source): the exported `sqlite3_facts_init`,
  `rusqlite::ffi::rusqlite_extension_init2(p_api)` (an unsafe fn), the `extern` declaration of the
  hidden C helper returning `&sqlite3Apis`, and the ABI functions. After init, `Connection::open`,
  statements and `create_scalar_function` are safe Rust (RAN in the spike), so `facts-sqlite` stays
  safe.
- Deny `unsafe_op_in_unsafe_fn` (warn by default in edition 2024).
- Keep `panic = "unwind"` (Cargo default, https://doc.rust-lang.org/cargo/reference/profiles.html).
  A panic escaping a plain `extern "C"` fn aborts the process
  (https://doc.rust-lang.org/reference/items/functions.html; RAN `lk/p.rs`: "non-unwinding panic.
  aborting"), and `-C panic=abort` leaves nothing to `catch_unwind`. Wrap every ABI body in one
  `guard(|| ...)` helper and test that no `extern "C" fn` skips it.

## 4. Guardrails

Block RAN against clippy 1.95 on `ws/`: no unknown-lint warnings, and every denied lint below fired
on a seeded bug (`unwrap`, indexing, `+`, `as u32`, undocumented unsafe, missing `# Safety`,
two unsafe ops in one block). `clippy.toml` allowances for tests also RAN OK.

```toml
# Cargo.toml (workspace root)
[workspace.lints.rust]
unsafe_op_in_unsafe_fn = "deny"
unused_must_use = "deny"
missing_debug_implementations = "warn"
unreachable_pub = "warn"
trivial_casts = "warn"
trivial_numeric_casts = "warn"
unused_lifetimes = "warn"
unused_qualifications = "warn"
non_ascii_idents = "deny"

[workspace.lints.clippy]
all = { level = "deny", priority = -1 }
pedantic = { level = "warn", priority = -1 }
unwrap_used = "deny"
expect_used = "deny"
panic = "deny"
unreachable = "deny"
todo = "deny"
unimplemented = "deny"
indexing_slicing = "deny"
string_slice = "deny"
arithmetic_side_effects = "deny"
cast_possible_truncation = "deny"
cast_possible_wrap = "deny"
cast_sign_loss = "deny"
as_conversions = "deny"
undocumented_unsafe_blocks = "deny"
multiple_unsafe_ops_per_block = "deny"
missing_safety_doc = "deny"
let_underscore_must_use = "deny"
dbg_macro = "deny"
print_stdout = "deny"
print_stderr = "deny"
mem_forget = "deny"
exit = "deny"
map_err_ignore = "deny"
wildcard_enum_match_arm = "deny"
fn_params_excessive_bools = "deny"
float_arithmetic = "deny"
module_name_repetitions = "allow"
missing_errors_doc = "allow"
missing_panics_doc = "allow"
must_use_candidate = "allow"

[profile.release]
overflow-checks = true
debug-assertions = true   # keep debug_assert! live in shipped builds; drop if too slow
panic = "unwind"
lto = "thin"
codegen-units = 1

[profile.dev.package."*"]
opt-level = 1
```

```toml
# clippy.toml
allow-unwrap-in-tests = true
allow-expect-in-tests = true
allow-indexing-slicing-in-tests = true
allow-panic-in-tests = true
allow-print-in-tests = true
allow-dbg-in-tests = true
```

- Each crate: `[lints] workspace = true`; CI runs `cargo clippy --workspace --all-targets -- -D
  warnings`.
- Release defaults to `overflow-checks = false` (https://doc.rust-lang.org/cargo/reference/profiles.html).
  RAN: an overflowing `u8` addition silently wrapped without it and panicked with it. The `arithmetic_side_effects`
  lint forces `checked_add`; overflow-checks backstops what it misses.
- Too noisy (allow locally via `#[expect(lint, reason = "...")]`): `arithmetic_side_effects` in
  handle code, `pedantic` as a group (warn only), `missing_docs`, `shadow_unrelated`. Add a CI grep
  rejecting `#[allow(`, since agents silence lints rather than fix code.
- **Miri** (READ https://github.com/rust-lang/miri): no foreign calls except the experimental,
  unsound `-Zmiri-native-lib`, little platform API. So rusqlite, `sqlite3.c` and real file locks are
  out. It can cover all of `facts-core` on in-memory storage, the handle table, and ABI functions
  that never touch SQLite (null pointers, bad lengths, `FactsText` slices); use blake3 `pure`. Not
  run here (not installed, needs nightly).
- **Sanitizers** (https://doc.rust-lang.org/unstable-book/compiler-flags/sanitizer.html): ASan
  works with uninstrumented C (weaker); MSan/TSan need everything instrumented. Run ASan on the FFI
  tests with `RUSTFLAGS=-Zsanitizer=address` and `CFLAGS=-fsanitize=address` for the `sqlite3.c`
  build. cargo-fuzz already uses ASan and needs nightly (https://rust-fuzz.github.io/book/cargo-fuzz/setup.html).
- **cargo-mutants** (https://mutants.rs/): finds code changes no test catches, the one check on
  agent-written tests. `--in-diff` covers a PR but is "not a substitute for a full test run"
  (https://mutants.rs/in-diff.html). Weekly full run on `facts-core` only.
- **cargo-deny** (https://embarkstudios.github.io/cargo-deny/checks/index.html): advisories, bans,
  licenses, sources; skip cargo-audit. Bans git dependencies and duplicates.
- **Coverage:** `cargo llvm-cov nextest --fail-under-lines N`
  (https://github.com/taiki-e/cargo-llvm-cov); branch coverage is nightly-only. Use as a ratchet.
- **nextest** (https://nexte.st/): process per test, which isolates the per-process
  `__SQLITE3_*` statics. No doctests; also run `cargo test --doc`.

| When | What |
|---|---|
| Every PR | fmt, clippy `-D warnings`, nextest + `--doc`, `cbindgen --verify`, C/C++ header compile, `cargo deny`, proptest 256 cases, 30 s fuzz smoke per target, `cargo mutants --in-diff` on core |
| Nightly | Miri on core, ASan on FFI tests, 10 min fuzz per target, `PROPTEST_CASES=10000`, llvm-cov ratchet, weekly full mutants |

Reason: Miri, sanitizers, fuzzing and mutants are slow and need nightly; the per-PR set must be
fast and never regress.

## 5. Design style

Precedent (all READ):

- rust-analyzer (https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/contributing/architecture.md,
  `.../style.md`): ids not references (opaque `FileId`), "syntax tree is a value type", boundary
  types are "POD types with public fields", "Avoid making a lot of code type parametric,
  especially on the boundaries between crates", preconditions in types, no `#[should_panic]`, data
  driven tests. Its salsa-based incrementality is the nearest relative of FactsLib.
- TigerBeetle (https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/TIGER_STYLE.md): assert
  liberally, "The only correct way to handle corrupt code is to crash", bounded loops, no recursion,
  sized types, deterministic simulator (VOPR).
- SQLite (https://www.sqlite.org/testing.html): fault injection at the Nth OOM or I/O call, then
  `PRAGMA integrity_check`; comparison against other engines.

Rules for this core:

1. Plain owned data (`struct`, `enum`, `Vec`, `String`), `#[derive(Debug, Clone, PartialEq)]`. No
   `Rc`/`RefCell`/`Arc` in core; locks only in `facts-ffi`.
2. Newtype ids (`KindId(u32)`) into `Vec`s read with `.get()`; no references between engine objects
   and no struct lifetimes.
3. Generics only for the `Storage` trait. No async, no `macro_rules!`, no `build.rs` in core.
4. One error enum per crate with a total `code()` match (no wildcard arm).
5. **Storage trait: yes** (ADR 0008). Beyond the ADR: in-memory storage is what Miri, the model
   tests and fuzzers run, and `FaultyStorage` needs the seam. Keep it coarse: batched rows, no
   cursors, no borrowed iterators.
6. **Decisions in Rust, not SQL**: staleness, orphaning and picks live in core as a pure
   `(state, input) -> (state, effects)` reducer. SQL-pushed joins are allowed only with an
   equivalence test against in-memory storage.
7. Invariants via a helper `invariant(cond, "msg")?` that returns an internal error, not a panic.

## 6. Model-based testing

Good fit: behaviour (what is stale, what reruns) is specified by a recompute-everything function.
proptest-state-machine 0.9.0 (https://proptest-rs.github.io/proptest/proptest/state-machine.html,
READ, not run) gives `ReferenceStateMachine` (model, transitions, preconditions) and
`StateMachineTest` (system under test, postconditions in `apply`), shrinks the transition list,
sequential only, heavier than plain properties.

Recommendation (judgment): two oracles.

- **Rust, `facts-tests`**: proptest-state-machine against core with in-memory and SQLite storage,
  plus `FaultyStorage` and corruption transitions. Fast, good shrinking.
- **C#, owner-readable**: a naive model class compared with the real package. CsCheck 5.0.2 has
  `SampleModelBased` (applies a random operation sequence to actual and model and compares;
  https://github.com/AnthonyLloyd/CsCheck/blob/master/README.md, READ); FsCheck 3.6.0 is the
  alternative. The owner can read and challenge this model, it tests the real ABI and free rules,
  and a different language avoids the same misunderstanding in both. If only one, choose C#; ADR
  0024's `cargo test` still needs Rust call-sequence proptest.

## 7. What the owner should learn

Rust Book (https://doc.rust-lang.org/book/; TOC from
https://raw.githubusercontent.com/rust-lang/book/main/src/SUMMARY.md):

- Read: 3.1 to 3.5, 4.1 to 4.3 (ownership, the real shift from C#), 5.1 to 5.3, 6.1 to 6.3, 8.1 to
  8.3, 9.1 to 9.3, 10.1 to 10.3 (lifetimes by skim), 11.1 to 11.3.
- Skim: 7.1 to 7.2, 13.1 to 13.2, 14.3 (workspaces), 15.1, 15.4, 16.3 to 16.4, 20.1 (unsafe).
- Skip: ch 2, 12, 17, 18, 19.3, 20.2 to 20.5, 21, proc macros.

Reviewable without Rust: the generated `facts.h` diff, SQL in tests, docs and ADRs, the C# model and
tests, test names and proptest's minimal failing sequences, CI config, the surviving-mutants list,
and `Cargo.toml` changes. Agents must flag any `unsafe`, `#[expect]`, new dependency or lint change.

## Could not confirm

- Not run: Miri, blake3 `pure` under Miri, ASan on the C build, cargo-mutants, nextest,
  proptest-state-machine, CsCheck. Run: the spike, cbindgen, std locks, slotmap, lints, overflow.
- clippy was 1.95 (nixpkgs), not 1.99; lint names may differ.
- `flock` on network filesystems (std docs are silent); cbindgen's no-macro-expansion claim is from
  its docs, not tested; the C# P/Invoke versus `nm -D` drift check is untested.
