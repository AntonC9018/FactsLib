# Working on FactsLib

Use the terms of [GLOSSARY.md](GLOSSARY.md). [The guide](docs/guide/README.md) says how the library
behaves, and the [ADRs](docs/adr) say why.

## Commands

`nix develop --command build/check.sh` runs every check. It also says how to update `facts.h`, which
is generated.

## Interfaces

Show the owner the public Rust, C and C# interface of a module, and wait for approval before writing
any of it. Keep everything else private.

Never make something public only for tests, whether they are ours or a host's.

## Rust

- The owner is new to Rust. Prefer simple code.
- Borrow (`&T`, or a view such as `JobView<'a>`) for anything used within one call or chunk. Use a
  typed id only for what is saved, held by C#, or refers into its own owner. No `Rc` or `RefCell`.
- No async. Write a macro only where a function cannot remove the repetition.
- Generics only for the storage trait.
- Decisions are pure functions in `facts-core`: state in, decision out.
- A broken invariant returns an internal error instead of panicking.
- Silence a lint only with `#[expect(..., reason = "...")]`.
