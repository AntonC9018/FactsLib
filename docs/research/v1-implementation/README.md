# Implementation plan for v1 (proposal)

Plan for [Build the v1 prototype](https://github.com/AntonC9018/FactsLib/issues/15). Sources:
[rust.md](rust.md) and [csharp.md](csharp.md), with the spikes next to them. Where this plan
differs from those findings, this plan is the recommendation.

The owner knows C# and no Rust, so the plan makes the Rust checkable without reading it.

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

- **Simple Rust only**: owned data, ids instead of references, no async, no macros, and no generics
  except for the storage trait.
- **Decisions in Rust first, not SQL.** Storage starts with simple batched row operations. A
  specialized query is added only when a measurement needs it, and is tested against the simple
  path. The views that hide orphans are promised to users, so they are tested against the engine.
- **Rust is the source of `facts.h`.** cbindgen generates it and CI fails if the committed file
  differs. The current draft is the starting point; its section comments are lost.
- **rusqlite without `modern_sqlite`**, so a host's SQLite may be as old as 3.45.3, and with a pinned
  copy of `sqlite3.c` in the repository.

## What replaces reviewing the Rust

1. **A reference model in C#**: a small, slow engine that works everything out again after each
   step. Random sequences of operations run on it and on the real engine, and must agree.
2. **Guide examples as tests**, included into the guide from compiled code.
3. **Crash tests** that kill the process, and storage that fails on the Nth write.
4. **Strict lints**: no panics, unchecked indexing, silent overflow or undocumented `unsafe`.
5. **Mutation tests** on the core: code is broken on purpose, and a test must notice.
6. **A second agent** reviews each ticket against the guide and the ADRs, without having written it.

Left out on purpose: an in-memory storage (SQLite in a temporary file does), a second model in Rust
(ADR 0024's property tests stay), and coverage targets.

## Order

Each ticket goes through every layer, makes its guide chapters' examples pass, and extends the model.

| # | Ticket | Guide | After |
| --- | --- | --- | --- |
| 1 | Fix the API problems found by the research | all | |
| 2 | Skeleton: one C function called from C#, both SQLite modes, dev shell, CI on Linux and Windows, package installed into an empty app | 19, 20 | |
| 3 | Facts in and out: declarations, generator, partitions, recording, current facts | 2, 16 | 1, 2 |
| 4 | Running: anchors, runs, chunks, staleness, early cutoff, `ExecuteAll`, crashes | 1, 3, 4, 5 | 3 |
| 5 | Removal: retraction, orphans, views | 8 | 4 |
| 6 | Manual entries, reruns and collisions | 12, 14 | 5 |
| 7 | Lookups and picks | 6 | 6 |
| 8 | Set lookups and blocking conditions | 7 | 7 |
| 9 | Files, attempt folders, cleanup | 9 | 6 |
| 10 | Publishing | 10 | 9 |
| | **The thesis pipeline can be built from here** | | 8, 10 |
| 11 | Job queries, history and lineage | 11 | 8 |
| 12 | Closures, options, blocking modes, progress | 13 | 8 |
| 13 | Computed properties | 15 | 8 |
| 14 | Changing the declarations | 17 | 8 |
| 15 | Damaged data, hostile calls, fuzzing | 18, 20 | 10 to 14 |
| 16 | The whole pipeline on the mock cohort, speed, release | all | 15 |

Tickets 5 and 6 come before lookups because together they decide which facts are current, and every
later feature reads current facts.

## Fixes for ticket 1

C#:

- `[Fact]` collides with xunit's `[Fact]`. Rename it, for example to `[FactKind]`.
- An optional output, `Rule<I, Classification?>`, looks the same as a required one at run time. Add
  a second factory, such as `OptionalRule`.
- A lookup of an optional input needs another signature, or `s.Name` gives a nullable warning.
- Say that `job.Inputs` is a generated view and not the record itself, and that the generator sees
  only rules declared in the same project.
- `Value` is forbidden as a property of every mapped type, not only of facts. `Year(int Value)` in
  the guide breaks this.
- Generated code must be `internal` when the fact is.
- `SplitOutputs` uses an undeclared `PdfInfo`, and `SubmittedAt` should be a `DateTimeOffset`.
- List the expressions a condition may use. Others compile, so the engine must refuse them.

C header:

- No way to pass the seed that shuffles sets in tests (chapter 7).
- No function that finds the fact a path belongs to (chapter 9).
- Lineage cannot tell a manual entry from a recorded fact (chapter 11).

## Risks

- A bug deep in the Rust will depend on agents to fix. Stepping from C# into Rust is documented only
  for Visual Studio on Windows, so errors carry their Rust location, and the engine can log to
  `ILogger`.
- Recalculating in Rust may miss the target of about a second for a cohort. Ticket 4 adds a
  benchmark, so this shows early.
- Not tested yet: the Windows build, mutation tests, and the tool that puts examples into the guide.
  Ticket 2 tries each of them.
