---
status: accepted
---

# Each attempt and change set writes files to its own folder; publishing copies them out

A job never writes to the folder the user browses. Each attempt gets its own folder inside the
engine folder, and so does each change set that writes files for manual entries. When the host asks,
the engine publishes: it makes an output folder match the files of the current facts.
So a recorded fact always points to a complete file, whatever a later attempt does, and the
published folder holds only readable names and current files.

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
- **Publish the files of one kind at a time, to a folder given with the call**: two kinds could
  replace each other's files, and nothing would notice. So a folder is declared with everything that
  goes into it.
- **Copy the file of a manual entry in `Save`**: the host had to put it somewhere first, and `Save`
  held the database while it copied. Writing it before `Save` works like a job.
- **Write through a function that the host passes**: closes and hashes the file by itself, but nests
  the host's code. A writer with `Complete` is one step more, and forgetting it deletes the file.
- **A folder for each file** (`0/Popescu Ion.pdf`): the same, with twice as many entries on disk.
- **Create files directly on the change set**: the first one needs an id from the database, so
  creating a file could wait for another writer. The change set returns a `FileSet` instead, once
  its folder is locked.
- **Keep one file when a rerun produces an identical one**: saves space until cleanup, but needs
  extra rows linking each attempt to versions it did not write.

## Consequences

- Renaming files means raising the rule's implementation version, which reruns its jobs. Every
  rerun keeps another copy until cleanup, even when the content is identical.
- The locks are always in a folder next to the database, named after it, so two processes always
  share them. With custom storage the host gives its location, always the same one for the same
  data. The files are there too unless the host chooses another folder. The database does not
  remember that choice, since a path stops being right when either is moved.
- The database and the folder of the files have the same random id, so that a wrong folder is
  noticed before facts of one database get the files of another. A database whose files are missing
  does not open until the host says where they are or gives them up (ADR 0032). The folder is
  created before the first file. A database in memory has a temporary one.
- A file on disk is named `<index>_<name>`, so a change set can write several with the same name.
  The database has the index apart from the name, and comparing facts ignores it. In the rare case
  that a file and a folder get the same name this way, creating the second one is an error.
- An output or manual entry can have only a file that its own attempt or change set wrote. Several
  of them can have the same one, so a cleanup deletes a file only when no kept fact has it. The file
  of another fact is copied. The file system shares the content if it can.
- A new attempt or change set always writes new files, so a repeated output or entry is a new
  version even if the content is the same. Jobs below compare only the hash.
- A change set with files holds a lock of its own until it is disposed, which then deletes the files
  that no saved entry has. `DeleteUnusedFiles` skips the folders of locked change sets. So neither
  waits for the other, however long the host works on a file, and a crash leaves nothing that a
  cleanup misses.
- `DeleteUnusedFiles` fails while a run is open, and goes on if a file cannot be deleted, which its
  result then names. The next run of a partition deletes the folders of its cancelled and
  interrupted attempts.
- Files are forced to disk before the flush that records them, and never overwritten.
- A new file cannot have a name that Windows cannot hold, on any system: no `< > : " | ? *` or
  control characters, no name or folder that ends in a dot or a space, and no reserved name such as
  `CON` or `NUL.txt`. So files can be moved to another system and published there, and a job with
  such a name fails where it is developed. Files in input folders can have such names, since the
  engine only reads them. Only a backslash and a drive such as `C:` at the start are refused there,
  because on Windows the path could then leave its folder.
- A job cannot make two files with the same name, ignoring case. Publishing ignores case too, so it
  could publish neither.
- An output folder is declared under a name, with the file properties of any fact kinds that go into
  it. Its path is given when a partition is opened, like that of an input folder. The database
  remembers neither, so edits are found only when publishing. Files that another partition or kind
  published to the same path are recognised by their recorded names and hashes, and stay.
- An output folder must not overlap with any folder that the open partitions use, or with that of
  the engine's files. Nothing can check the partitions that are not open.
- A lost file of the engine is noticed only when it must be copied. Checking all of them would read
  the whole disk each time.
- Rows stay after cleanup, so the trace and publishing still work. Pruning rows, which is not in
  v1, must keep what publishing needs to recognise its own files.
- All file handling is in the Rust core, so bindings need none of their own. `Publish` blocks its
  caller. The host may call it on another thread and cancel it through a handle that the core
  checks between files and between blocks of a large one. The C# package ties that handle to a
  `CancellationToken`.

Behaviour: [Files](../guide/09-files.md), [Publishing](../guide/10-publishing.md).
