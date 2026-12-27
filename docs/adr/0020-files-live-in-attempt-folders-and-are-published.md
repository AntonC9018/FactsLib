---
status: accepted
---

# Each attempt writes files to its own folder; publishing copies them out

A job never writes to the folder the user browses. Each attempt gets its own folder inside the
engine folder, and its facts record paths relative to it. When the host asks, the engine publishes:
it makes a folder of the host's choice match the files of the current facts. So a recorded fact
always points to a complete file, whatever a later attempt does, and the published folder holds
only readable names and current files.

## Considered Options

- **Write to the output folder, named by job identity** (ADR 0015 before): a rerun that fails or
  crashes replaces a file that the current fact still describes.
- **Swap a finished staging folder into place**: replaces the whole folder to change one file, and
  cannot keep files the user added.
- **Symlinks or hard links in the output folder**: copying the folder copies the links, and editing
  a hard-linked file in place changes the internal one.
- **Names chosen when publishing, or a template per fact kind**: renames without rerunning jobs,
  but the engine could no longer work from recorded names alone. Templates are #29.
- **A stored list of published files**: a second record to keep right across crashes. The versions
  already hold every name and hash.
- **Keep one file when a rerun produces an identical one**: saves space until cleanup, but needs
  extra rows linking each attempt to versions it did not write.

## Consequences

- Renaming files means raising the rule's implementation version, which reruns its jobs. Every
  rerun keeps another copy until cleanup, even when the content is identical.
- The engine folder holds the internal files and the run locks. Built-in SQLite keeps it next to
  the database and names it after the database, so two processes always share the same locks. With
  custom storage the host gives its location, always the same one for the same data.
- A job that outputs another fact's file copies it, so every fact owns its file.
- A manual entry's file is copied into a folder of its own, so it depends neither on the published
  folder nor on an attempt's. Recording it and `DeleteUnusedFiles` take one lock in the engine
  folder, so they never overlap.
- Files are forced to disk before the flush that records them, and never overwritten.
- A new file cannot have a name that Windows cannot hold, on any system: no `< > : " | ? *` or
  control characters, no name or folder that ends in a dot or a space, and no reserved name such as
  `CON` or `NUL.txt`. So files can be moved to another system and published there, and a job with
  such a name fails where it is developed. Files in input folders can have any name their system
  allows, since the engine only reads them.
- A job cannot make two files with the same name, ignoring case. Publishing ignores case too, so it
  could publish neither.
- Publishing is not declared on a fact kind, and the engine does not remember the folder. Edits
  are found only when publishing, since only then is the folder known.
- Rows stay after cleanup, so the trace and publishing still work. Pruning rows, which is not in
  v1, must keep what publishing needs to recognise its own files.
- All file handling is in the Rust core, so bindings need none of their own. `Publish` blocks its
  caller. The host may call it on another thread and cancel it through a handle that the core
  checks between files and between blocks of a large one. The C# package ties that handle to a
  `CancellationToken`.

Behaviour: [Files](../guide/09-files.md), [Publishing](../guide/10-publishing.md).
