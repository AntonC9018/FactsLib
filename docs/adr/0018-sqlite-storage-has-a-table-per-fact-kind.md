---
status: accepted
---

# Built-in SQLite storage has a table per fact kind

The built-in SQLite storage generates one table per fact kind, with one row per fact version and
columns for each property's fingerprint and readable value (ADR 0011). A lookup is one index
search on its columns, a version is one row, and EF Core can map the tables and per-kind current
views directly (#30).

## Considered Options

- **One shared table with a row per property value**: no DDL when declarations change, but a
  version takes a row per property, a lookup on two properties joins the table with itself, and EF
  needs a pivoting view per kind that SQLite cannot index.

## Consequences

- The engine saves its declarations in the database and compares them on open, for every host. An
  explicit `Migrate` call creates tables and columns for added fact kinds and properties; until
  the declarations match, every other call fails. Existing versions read an added property as
  missing (ADR 0011); to fill it in, the host raises the implementation version of the rules that
  output it, or rescans an input kind. Other changes to fact kinds are refused in v1 (#31).
- A changed rule declaration is saved by `Migrate` as the rule's next declaration version, so
  shared host code that changes many declarations needs no manual bumps. The host's
  implementation version covers only the rule's code. Changed blocking conditions are saved without
  a new version (ADR 0028).
- One counter numbers the versions of all kinds and the partitions, so an id is unique in the
  database. A fact's id is its first version's id. A pointer into a kind's table needs no kind when
  a declaration already names it.
- When a rule's anchor moves to another kind, its old jobs therefore match no fact of the new kind,
  so they and their outputs are orphaned instead of passing to unrelated new jobs.
- `Migrate` accepts a removed rule and orphans all its jobs, since outputs that nothing updates
  would look current. Their rows stay, so adding the rule back makes them current again. Renaming a
  rule removes it and adds a new one, so all its jobs run again.
- A derived kind's row also names its job (rule and anchor id, see below), or none for a manual
  entry. Unique indexes allow one current row per key and job, and one manual entry per key.
- Attempts share one table across rules, since every attempt has the same columns. An attempt
  names its job by its rule and its anchor's fact id, which stays the same across the anchor's
  versions. A singleton's anchor id is its partition's id, so every job is a rule and an anchor id
  and no table needs a special case. Jobs have no table of their own.
- Observations share one table, with fixed columns for the fingerprints a lookup searched with:
  two in v1, more added when a declaration needs them. A set lookup takes a row per fact it found
  (ADR 0027). The declaration version of the observing attempt says what each column holds, so every
  declaration version is kept until pruning removes it with its observations.
- Indexes that search by values, including lookups and the current rows of a key, start with the
  partition, since the same key in two partitions is two facts. Indexes on ids do not.
- Built-in storage registers the engine's projection hash as a SQL function, so a staleness check
  compares hashes inside the query. Storage without it returns the changed rows' fingerprints and
  the engine hashes them; both paths call the same Rust function.
- `ListCurrent` may filter on any property; without an index it scans the kind's current rows in
  the partition. A kind can optionally declare extra indexed properties, which `Migrate` creates.
- A process holds one copy of SQLite, so host queries (EF or raw SQL) on the same file cannot
  clear the engine's locks. The engine calls SQLite only through a function table: by default its
  own bundled, hidden copy; when the host supplies one (the C# package loads the engine as an
  extension of the SQLite .NET already uses), the host's. The engine refuses a host SQLite older
  than its minimum. A spike verified both modes in one binary (`research/host-supplied-sqlite`).
- The engine opens its own connections and never takes part in a host's transaction, whose rollback
  would undo the engine's writes. The host's rows and facts therefore cannot be saved together in
  v1; data that must agree with the facts should be a fact. Running host SQL inside a flush could be
  added later without changing anything else.
- Custom storage chooses its own layout.
