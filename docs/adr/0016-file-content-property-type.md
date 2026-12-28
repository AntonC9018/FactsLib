---
status: accepted
---

# A file content property type, with file helpers in the core

Facts that describe a file hold a file content value: the file's path, size, modification time and a
BLAKE3 hash of its content. The path is relative to an input folder the host declares or to the
folder of the attempt or change set that wrote the file (ADR 0020). Projections see only the hash.
The core offers helpers that reuse the old hash when size and modification time are unchanged, and
that check the files of all current facts, also those in input folders. Every host needs this, and
it is easy to get wrong.

## Considered Options

- **Host-chosen stand-in in ordinary properties** (ADR 0011): every host re-implements
  stat-then-hash, and consumers that project size and modification time re-run when only those
  change.
- **A generic stamp and hash**: also fits HTTP ETags or row versions, but v1 has only files.
  Generalizing is #28.
- **Host maps each fact to its path**: the engine could not check files without calling the host.
- **A path template per fact kind**, such as `packages/{student}.zip`: also parses files the
  engine never recorded, but allows only key properties in names, needs escaping and case rules,
  and needs a second template for manual entries. It is #29.
- **Payload blobs stored by the engine**: copies large files into storage. Still deferred.
- **No check of written files**: hand edits go unnoticed until a rebuild overwrites them.

## Consequences

- Size and modification time only let the helper skip hashing. Staleness is decided by the hash
  (ADR 0003). The helper can be told to re-hash everything, as a full rescan used as a consistency
  check (ADR 0004) must.
- A file that changed less than two seconds before it was hashed, or in the future, is marked to be
  hashed again, since another change could leave the same size and time. Written files have no mark,
  since nothing should change them.
- The time and the mark are the only parts of a version that change in place. If a check, or a
  save of a fact that is otherwise the same, finds the same content with another time, it updates
  every current fact that has the file. It makes no new version, since nothing could tell the two
  apart except by the time.
- In C the helpers are conveniences for input files: a host may fill in the value itself, using the
  streaming hasher (ADR 0005). In C# a `FactFile` comes only from the helpers or from a saved fact,
  so its hash always comes from a real file.

Behaviour: [Files](../guide/09-files.md), [Publishing](../guide/10-publishing.md).
