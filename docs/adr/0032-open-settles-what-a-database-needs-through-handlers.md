---
status: accepted
---

# `Open` settles what a database needs through handlers

A database can need a decision of the host before it can be used: its declarations differ from the
code's, or its files are missing. In C#, `Open` takes an object with a required handler for each of
these. It calls the handler of what is needed, and returns only an engine that is ready. Each
handler gets an object with just the calls that can settle its case.

## Considered Options

- **A flag on the engine for each need** (`NeedsMigration`, before): a host that does not check one
  gets an engine on which every call fails. It cannot tell that a new version added another flag.
- **One handler with a `switch`**: also compiles when a case is missing.
- **A result with cases that the host matches**: the same, and longer in a host that always
  migrates.
- **An option for what to do**: enough to migrate always, but not to make a backup first or ask the
  user for a folder.

## Consequences

- A new kind of need is a new required property, so hosts that do not handle it stop compiling.
- If a handler settles nothing, `Open` closes the engine and fails with an error that names the
  handler.
- A database without the engine's tables gets them without a question, since nothing can be lost.
- C has no callbacks here. The host asks what is needed after opening, settles it, and asks again.
  Until then other calls fail.
- Ready-made handlers and a hook for new databases are not in v1
  ([#119](https://github.com/AntonC9018/FactsLib/issues/119)). Neither is recognising folders that
  the database had before ([#120](https://github.com/AntonC9018/FactsLib/issues/120)).

Behaviour: [Files](../guide/09-files.md),
[Changing the declarations](../guide/17-changing-declarations.md).
