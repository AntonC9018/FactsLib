# Working on FactsLib

Use the terms of [GLOSSARY.md](GLOSSARY.md). [The guide](docs/guide/README.md) says how the library
behaves, and the [ADRs](docs/adr) say why.

## Before the public package

Nothing is released yet. Until the public package is, change the C ABI, the C# and Rust interfaces
and the database format freely. Do not keep compatibility with older versions. Do not tell the owner
that a change breaks it, or that a database with other declarations cannot be opened. But if a
planned feature is known to need a parameter, add it now, as with `hashing`, so that signatures do
not change later.

## Commands

`nix develop --command build/check.sh` runs the quick checks. Use it while working. It also says how
to update `facts.h`, which is generated.

`nix develop --command build/check.sh --full` runs every check. Use it once, when a change is
finished. CI runs it on every push to a pull request.

## Folders

`crates/` has the Rust engine, and `dotnet/` everything .NET. In `dotnet/Library`, put code in the
folder of its feature, such as `Queries`, and its tests in the same folder of `FactsLib.Tests`.
Code that both the generator and the analyzer need goes in `dotnet/CodeGeneration/Shared`.

## Interfaces

Show the owner the public Rust, C and C# interface of a module, and wait for approval before writing
any of it. Keep everything else private.

Never make a constructor or method public only so that tests can create or mock something. Keep it
internal, or put it in a test package. An option that changes how the engine runs, such as the
shuffle seed, may be public even if it is mostly for tests.

## Rust

- The owner is new to Rust. Prefer simple code.
- Borrow (`&T`, or a view such as `JobView<'a>`) for anything used within one call or chunk. Use a
  typed id only for what is saved, held by C#, or refers into its own owner. Where neither works,
  share data that never changes through `Arc`. Avoid shared data that can change, such as `RefCell`,
  in `facts-core`.
- No async. Write a macro only where a function cannot remove the repetition.
- Public types and functions are generic only over the storage trait. Private code may use generics
  wherever they help.
- Decisions are pure functions in `facts-core`: state in, decision out.
- A broken invariant returns an internal error instead of panicking.
- Silence a lint only with `#[expect(..., reason = "...")]`.
