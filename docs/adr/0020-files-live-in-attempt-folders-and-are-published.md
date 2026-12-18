---
status: accepted
---

# Each attempt writes files to its own folder; publishing copies them out

A job never writes to the folder the user browses. Each attempt gets its own folder inside the
engine folder, such as `theses.db.facts/files/attempts/8123/Popescu Ion.zip`, and its facts record
paths relative to it. When the host asks, the engine publishes: it makes a folder of the host's
choice match the files of the current facts. So a recorded fact always points to a complete file,
whatever a later attempt does, and the published folder holds only readable names and current
files.

## Considered Options

- **Write to the output folder, named by job identity** (ADR 0015 before): a rerun that fails or
  crashes replaces a file that the current fact still describes.
- **Swap a finished staging folder into place**: replaces the whole folder to change one file, and
  cannot keep files the user added.
- **Symlinks or hard links in the output folder**: copying the folder copies the links, and editing
  a hard-linked file in place changes the internal one.
- **Names chosen when publishing, or a template per fact kind**: renames without rerunning jobs,
  but the engine could no longer work from recorded names alone; templates are #29.
- **A stored list of published files**: a second record to keep right across crashes; the versions
  already hold every name and hash.
- **Keep one file when a rerun produces an identical one**: saves space until cleanup, but needs
  extra rows linking each attempt to versions it did not write.

## Files and folders

- The engine folder holds these internal files and the run locks. Built-in SQLite keeps it next to
  the database and names it after the database, so two processes always share the same locks. With
  custom storage the host gives its location, always the same one for the same data.
- A path is relative to the folder of the attempt that wrote the version, which the version already
  names. Recording a path outside it is an error. A job that outputs another fact's file copies it
  into its own folder, so every fact owns its file.
- Recording a manual entry copies its file into a folder of its own, such as
  `manual/<kind>/<version id>/`, so it depends neither on the published folder nor on an
  attempt's.
- Files are forced to disk before the flush that records them, and never overwritten.
- Input files stay where they are. The host declares typed input folders, such as scans and theses,
  and gives their locations when it opens a partition. Facts store the folder's name and a relative
  path, so moving a folder changes a setting and no fact.
- Rule code only sees files it can open or create, never where input or published folders are.

## Publishing

- A call names the folder, a fact kind and its file property. No declaration mentions publishing,
  and the engine does not remember the folder. It refuses a folder that overlaps an input folder or
  the engine folder.
- It replaces or deletes a file only if some version recorded that name with that content.
  Everything else belongs to the user. An edited file is left alone and reported, until the host
  either records it as a manual entry or publishes with permission to overwrite it.
- A file whose job is stale is still published, and reported as outdated. A file whose fact is no
  longer current is deleted.
- When two current facts record the same name, ignoring case, neither is published, an unedited
  file already there is removed, and both facts are reported.
- A file that cannot be written is reported and the others continue. Each copy is written beside its
  target and renamed over it, so publishing again finishes what a crash or an error left undone.
- The copy keeps the modification time, so only files whose size or time differ are hashed. File
  systems with copy-on-write share the content.
- A check-only mode reports the same without changing anything. Edits are found only by these two,
  since only then is the folder known.
- Publishing is allowed during a run and covers what was flushed so far.

## Cleanup

- `DeleteUnusedFiles` deletes every file in the internal folder that no kept fact points to: files
  of replaced versions, rejected results, withdrawn manual entries and failed attempts, and files
  never recorded. It runs only when the host asks, so a failed job's files can be inspected, and
  fails while any partition has an open run. It never overlaps with recording a manual entry's file:
  both take one lock in the engine folder.
- It keeps the files of current versions, held-back candidates, those under a manual entry and
  orphaned outputs, since all of them may become current again.
- Folders of cancelled and interrupted attempts are deleted when the next run starts.
- Rows stay, so the trace and publishing still work. Pruning rows, which is not in v1, must keep
  what publishing needs to recognise its own files.

## Consequences

- Renaming files means raising the rule's implementation version, which reruns its jobs.
- Every rerun keeps another copy until cleanup, even when the content is identical.
- All of this is in the Rust core, so bindings need no file handling of their own. `Publish` blocks
  its caller; the host may call it on another thread and cancel it through a handle that the core
  checks between files and between blocks of a large one. The C# package ties that handle to a
  `CancellationToken`.
