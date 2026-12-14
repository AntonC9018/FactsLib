---
status: proposed
---

# A stamped hash property type, with file helpers in the core

Facts that describe content outside the engine, such as a scanned PDF or a generated ZIP, hold a
stamped hash: a cheap stamp and a BLAKE3 hash of the content. Projections see only the hash. The
core offers helpers for files: given a path and the previous version's value, a helper packs the
modification time and size into the stamp, reuses the old hash when the stamp is unchanged, and
otherwise hashes the file itself. On startup, a helper re-checks the files the host names for
current outputs and reports mismatches as drift, so the host can ask whether to rebuild or keep
the edit as an override.

## Considered Options

- **Host-chosen stand-in in ordinary properties** (ADR 0011): every host re-implements
  stat-then-hash, and consumers that project size and modification time re-run when only those
  change.
- **A file type with path, size, modification time and hash**: the path is already the fact's key
  or another property, and size only strengthens the stamp.
- **Payload blobs stored by the engine**: copies large files into storage; still deferred.
- **No check of written files**: hand edits go unnoticed until a rebuild overwrites them.

## Consequences

- The type is generic: other sources use their own stamp, such as an HTTP ETag or a row version.
  Host hooks for such sources are not in v1.
- A file changed within the stamp's clock tick looks unchanged; the helper re-hashes files whose
  modification time is too close to when the stamp was taken.
- The startup check reports outputs of jobs with an unfinished attempt as unfinished, not as
  edited.
- Hosts that keep rebuilds byte-identical, for example by fixing ZIP entry timestamps, get early
  cutoff downstream.
