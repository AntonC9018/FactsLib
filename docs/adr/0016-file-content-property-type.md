---
status: proposed
---

# A file content property type, with file helpers in the core

Facts that describe a file, such as a scanned PDF or a generated ZIP, hold a file content value:
the file's path relative to a root the host declares, its size, its modification time and a BLAKE3
hash of its content. Projections see only the hash. The core offers helpers. Given a path and the
previous version's value, one reuses the old hash when size and modification time are unchanged,
and otherwise hashes the file itself. On startup, another re-checks the file of every current fact
and reports changed or missing files as drift, so the host can ask whether to rebuild or keep the
edit as an override. A third classifies the files under the root as current, litter (only older
versions recorded the path) or unknown.

## Considered Options

- **Host-chosen stand-in in ordinary properties** (ADR 0011): every host re-implements
  stat-then-hash, and consumers that project size and modification time re-run when only those
  change.
- **A generic stamp and hash**: also fits HTTP ETags or row versions, but v1 has only files;
  generalizing is #28.
- **Host maps each fact to its path**: the engine could not check files without calling the host.
- **A path template per fact kind**, such as `packages/{student}.zip`: also parses files the
  engine never recorded, but allows only key properties in names, needs escaping and case rules,
  and needs a second template for overrides; it is #29.
- **Payload blobs stored by the engine**: copies large files into storage; still deferred.
- **No check of written files**: hand edits go unnoticed until a rebuild overwrites them.

## Consequences

- A file can live anywhere under the root; an override's version carries its own path, so its file
  need not sit where the job writes.
- Moving a file changes its path but not its hash, so consumers stay up to date.
- Storage indexes paths, so a known file maps back to its fact. A file the engine never recorded,
  such as one the user drops in, stays unknown.
- Size and modification time only let the helper skip hashing; staleness is still decided by the
  hash (ADR 0003). Because a skipped hash can miss an edit that keeps both, the helper can be
  told to re-hash every file, as a full rescan used as a consistency check (ADR 0004) must.
- A file changed within one clock tick of being checked looks unchanged; the helper re-hashes
  files whose modification time is too close to when it was read.
- The helpers are conveniences: a host may fill in the value itself, using the streaming hasher
  (ADR 0005).
- The startup check runs in chunks, so the host can report progress and cancel it. It reports
  outputs of jobs with an cancelled or interrupted attempt as unfinished, not as edited.
- Hosts that keep rebuilds byte-identical, for example by fixing ZIP entry timestamps, get early
  cutoff downstream.
