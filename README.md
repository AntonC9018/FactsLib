# FactsLib

An embeddable incremental computation engine:
it records facts and their dependencies, and works out what to recompute after a change.

The host application declares rules and runs the jobs;
the engine records what each job actually read and reports which jobs are stale.
A job reruns only when a property it depends on really changed,
so propagation stops early when a rerun produces the same result.

## Design

- **Rust core behind a C ABI**, with thin host bindings; C# is the first host.
- **Domain-agnostic**: business logic stays in host code; the engine compares hashes of declared
  properties.
- **The engine plans, the host executes**: slow work never runs inside an engine transaction.
- **Immutable fact versions** with current pointers, manual entries and retractions.
- **Pluggable storage**, with SQLite built in.

## Status

In development: so far the C# package only loads the engine.
The [guide](docs/guide/README.md) explains every planned feature, from the basics up.
See [GLOSSARY.md](GLOSSARY.md) for the domain language and [docs/adr](docs/adr) for decisions.
