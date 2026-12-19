# Implementation plan for v1 (proposal)

Plan for [Build the v1 prototype](https://github.com/AntonC9018/FactsLib/issues/15). Sources:
[rust.md](rust.md) and [csharp.md](csharp.md), with the spikes next to them. Where this plan
differs from those findings, this plan is the recommendation.

The owner can read Rust but has not written any, and wants to learn it here. The automatic checks
therefore have to catch what review misses.

## Structure

| Part | Contents |
| --- | --- |
| `facts-core` | All decisions: staleness, orphans, picks, collisions. Bans `unsafe` |
| `facts-sqlite` | Tables and queries behind the storage trait. Bans `unsafe` |
| `facts-sqlite-init` | Connects the bundled or the host's SQLite. Small, `unsafe` |
| `facts-ffi` | The C functions, handles and panic guard. `unsafe` |
| C# package | Binding, `ExecuteAll`, source generator |
| C# tests | Guide examples, reference model, crash tests |

`facts-sqlite-init` is separate because the tests of `facts-sqlite` need a connected SQLite too.

- **Simple Rust**: no async, since SQLite and the C functions block and the slow work runs in C#.
  The rest is under [Rust style](#rust-style).
- **Decisions in Rust first, not SQL.** Storage starts with simple batched row operations. A
  specialized query is added only when a measurement needs it, and is tested against the simple
  path. The views that hide orphans are promised to users, so they are tested against the engine.
- **Rust is the source of `facts.h`.** cbindgen generates it and CI fails if the committed file
  differs. The current draft is the starting point; its section comments are lost.
- **The newest SQLite, 3.55.0 or later**, through rusqlite with `modern_sqlite`. A host that brings
  its own SQLite needs at least this version. Microsoft.Data.Sqlite 11.0.1 brings 3.53.4, so
  such a host also references the `SQLite` package 3.55.0 (checked on Linux). `sqlite3.c` is a
  pinned copy in the repository.
- **One memory area per chunk.** What a chunk reads and outputs goes into a few large buffers, freed
  together when it ends, and facts refer to them by position. Only one type grows these buffers, so
  a memory limit can be added there after v1. No custom allocator.
- **C# settings from [MoodleTestGen](https://github.com/AntonC9018/MoodleTestGen)**:
  `Anton.CodingRules`, `.editorconfig`, `AGENTS.md`, `net10.0`, warnings as errors. Only the project
  that calls the C functions allows unsafe code.

## Catching mistakes

1. **A reference model in C#**: a small, slow engine that works everything out again after each
   step. Random sequences of operations run on it and on the real engine, and must agree.
2. **Guide examples as tests**, included into the guide from compiled code.
3. **Crash tests** that kill the process, and storage that fails on the Nth write.
4. **Strict lints, all as errors**: clippy's `all` and `pedantic`, plus no panics, unchecked
   indexing, silent overflow or undocumented `unsafe`. A lint is silenced only with a reason.
5. **Mutation tests** on the core: code is broken on purpose, and a test must notice. Pull requests
   test the changed code, a weekly job everything.
6. **Memory checks**: AddressSanitizer on the C functions, with `sqlite3.c` compiled for it too, and
   Miri on the `unsafe` code that does not reach SQLite, since Miri cannot run C. Both need the
   nightly Rust compiler, pinned, in CI only. Releases are built with the stable one.
7. **A second agent** reviews each ticket against the guide and the ADRs, without having written it.

Left out on purpose: an in-memory storage (SQLite in a temporary file does), a second model in Rust
(ADR 0024's property tests stay), and coverage targets.

## Reviewing

The owner approves the interface of each module before it is implemented. A ticket starts with the
public Rust and C# signatures, their doc comments and an example of use.

Each ticket is one pull request. The change to `facts-core` is kept apart from the rest and small
enough to read. The owner asks about any Rust that is unclear.

## Rust style

For `AGENTS.md`. Only what the linter cannot check:

- Borrow (`&T`, or a view such as `JobView<'a>`) for anything used within one call or chunk. Use a
  typed id only for what is saved, held by C#, or refers into its own owner. No `Rc` or `RefCell`.
- No async. Write a macro only where a function cannot remove the repetition.
- Generics only for storage.
- Decisions are pure functions in `facts-core`: state in, decision out.
- A broken invariant returns an internal error through `invariant(...)`.
- Keep everything private except the module's approved interface.

## CI, releases and consumer tests

Same shape as MoodleTestGen: `ci.yml` on pull requests and `main`, actions pinned by commit, tested
packages kept as an artifact, and a GitHub release that publishes those exact bytes to NuGet with
trusted publishing. Differences, because the package contains native code:

1. `natives`: build the Rust library on Linux (glibc 2.28) and Windows, and run all tests on each.
2. `pack`: one job puts both libraries into one package and uploads it.
3. `consumer`: Linux and Windows each install that package and run a program. `cargo` is blocked, as
   `npm` is in MoodleTestGen, so a package that still needs Rust fails.

The release check already accepts only a fully successful run, so uploading before step 3 is safe.

Nothing goes to crates.io in v1: the Rust library ships inside the NuGet package,
and an API for Rust hosts is a later idea (#46).

Improvements to the consumer tests:

- **Real projects instead of C# inside Python strings**: `tests/Consumers/<name>/`,
  which the IDE and CodingRules also see. The first is the program from chapter 1 of the guide.
- **Use `Anton.SourceGeneration.PackageTesting`** 1.1.0 or later. It can test packages that are
  already built, so CI tests the exact files that get published, and it can block `cargo`.
- **Check behaviour**: run, kill and run again, then compare what ran.
- **Later, one shared copy of the release scripts.** `package_artifact.py` and `prepare_release.py`
  exist in both CodingRules and MoodleTestGen, with differences. FactsLib would be the third copy.

thesis_automation gets the same CodingRules and `.editorconfig`, but no CI. Its `AGENTS.md` already
has the same standards, with a few of its own.

## Order

Each ticket goes through every layer, makes the examples of its guide chapters pass, and extends the
model.

| # | Ticket | Guide | After |
| --- | --- | --- | --- |
| 1 | Update the guide and `facts.h` to [the new API](api.md) | all | |
| 2 | Skeleton: one C function called from C#, both SQLite modes, dev shell, lints, CodingRules | 19, 20 | |
| 3 | CI, package, consumer tests and NuGet publishing | | 2 |
| 4 | Facts in and out: declarations, generator, partitions, recording, current facts | 2, 16 | 1, 2 |
| 5 | Running: anchors, runs, chunks, staleness, early cutoff, `ExecuteAll`, crashes | 1, 3, 4, 5 | 4 |
| 6 | Removal: retraction, orphans, views | 8 | 5 |
| 7 | Manual entries, reruns and collisions | 12, 14 | 6 |
| 8 | Lookups and picks | 6 | 7 |
| 9 | Set lookups and blocking conditions | 7 | 8 |
| 10 | Files, attempt folders, cleanup | 9 | 7 |
| 11 | Publishing to a folder | 10 | 10 |
| | **The thesis pipeline can be built from here** | | 9, 11 |
| 12 | Job queries, history and lineage | 11 | 9 |
| 13 | Closures, options, blocking modes, progress | 13 | 9 |
| 14 | Computed properties | 15 | 9 |
| 15 | Changing the declarations | 17 | 9 |
| 16 | Damaged data, hostile calls, fuzzing | 18, 20 | 11 to 15 |
| 17 | The whole pipeline on the mock cohort, speed, release | all | 16 |

Tickets 6 and 7 come before lookups because together they decide which facts are current, and every
later feature reads current facts.

## Fixes for ticket 1

The new C# API is in [api.md](api.md). Other C# fixes:

- A lookup of an optional input needs another signature, or `s.Name` gives a nullable warning.
- Say that `job.Inputs` is a generated view and not the record itself, and that the generator sees
  only rules declared in the same project.
- Generated code must be `internal` when the fact is.
- `SplitOutputs` uses an undeclared `PdfInfo`, and `SubmittedAt` should be a `DateTimeOffset`.
- List the expressions a condition may use. Others compile, so the engine must refuse them.

C header:

- No way to pass the seed that shuffles sets in tests (chapter 7).
- No function that finds the fact a path belongs to (chapter 9).
- Lineage cannot tell a manual entry from a recorded fact (chapter 11).

## Risks

- Bugs deep in the Rust are hard to step into. Stepping from C# into Rust is documented only
  for Visual Studio on Windows, so errors carry their Rust location, and the engine can log to
  `ILogger`.
- Recalculating in Rust may miss the target of about a second for a cohort. Ticket 5 adds a
  benchmark, so this shows early.
- CodingRules will also check the guide's examples once they are compiled, so some may need another
  style, such as named arguments.
- Not tested yet: the Windows build, mutation tests, and the tool that puts examples into the guide.
  Tickets 2 and 3 try each of them.
