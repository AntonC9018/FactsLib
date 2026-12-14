---
status: proposed
---

# A file content property type, with file helpers in the core

Facts that describe a file, such as a scanned PDF or a generated ZIP, hold a file content value:
the file's size, its modification time and a BLAKE3 hash of its content. Projections see only the
hash. The core offers helpers: given a path and the previous version's value, a helper reuses the
old hash when size and modification time are unchanged, and otherwise hashes the file itself. On
startup, a helper re-checks the files the host names for current outputs and reports mismatches
as drift, so the host can ask whether to rebuild or keep the edit as an override.

## Considered Options

- **Host-chosen stand-in in ordinary properties** (ADR 0011): every host re-implements
  stat-then-hash, and consumers that project size and modification time re-run when only those
  change.
- **A generic stamp and hash**: also fits HTTP ETags or row versions, but v1 has only files;
  generalizing is #28.
- **Storing the path in the value**: the path is already the fact's key or another property.
- **Payload blobs stored by the engine**: copies large files into storage; still deferred.
- **No check of written files**: hand edits go unnoticed until a rebuild overwrites them.

## Consequences

- A file changed within one clock tick of being checked looks unchanged; the helper re-hashes
  files whose modification time is too close to when it was read.
- The startup check reports outputs of jobs with an unfinished attempt as unfinished, not as
  edited.
- Hosts that keep rebuilds byte-identical, for example by fixing ZIP entry timestamps, get early
  cutoff downstream.
