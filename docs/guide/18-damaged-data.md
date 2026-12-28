# 18. Damaged data

Only the engine should write to its tables. If a faulty disk or another program damages them anyway,
the engine does not crash, and does not delete results because one row is broken.

## What is checked

| When | What |
| --- | --- |
| On opening | Tables, columns and indexes match the saved declarations |
| On writing | SQLite's own constraints |
| On reading | Values can be decoded, and rows that others point to exist |
| Before a job gets a value | The value still matches its fingerprint |
| On request | Everything |

```csharp
await foreach (var problem in engine.FullCheck(ct))
    Console.WriteLine(problem);
```

`FullCheck` runs SQLite's integrity check, hashes every row and follows every reference. It recovers
in the same way as the checks above.

## What happens to a broken row

It is **unreadable**, which is different from missing. If it counted as missing, everything below
would be rebuilt without it or removed. Instead, the jobs that read it wait:

| Broken row | What happens |
| --- | --- |
| Derived fact | Its job is stale and makes it again |
| Input fact | Reported, until a rescan or a new version replaces it |
| Manual entry | Reported, until the user enters it again, restores it or withdraws it |
| Attempt or observation | The job is stale and runs again. Its results still count |
| Declarations | Opening fails, and `Migrate` writes them again |
| Old rule declaration | Observations that need it are unreadable, so their jobs run again |

The engine does not repair rows, since it cannot know whether the value or its fingerprint is the
wrong one. A bad manual entry does not stop the jobs underneath.

A lookup cannot find a fact by a damaged fingerprint. If that property is in the key, the jobs
wait. Otherwise only `FullCheck` notices, and until then jobs run as if the fact did not match.

A report lists all unreadable facts.

## Broken tables and files

- `Migrate` creates a missing index again. Rows that turn out to be duplicates become unreadable.
- It creates a missing table or column empty. The lost rows become unreadable.
- An extra column, or one with a changed type, makes opening fail. The error names the column, and
  `Migrate` does not drop it.
- If the database file itself is damaged, calls fail with an error that says so, and `FullCheck`
  lists the damaged tables. Restore a backup of the database and the folder of its files, or start a
  new database and move the old folder away.
- If the folder of the files is missing, [`Open` asks the host](09-files.md#where-the-files-are).

An edit that changes both the value and its fingerprint cannot be detected. An edited input works
like any change. An edited derived fact works like a correction nobody recorded, until its job runs
again.

## What is saved

A mark for each broken row, in a short transaction of its own. Staleness needs it, because it
compares fingerprints and would not notice a damaged long value. A mark stops counting once a
valid row replaces the broken one, and `FullCheck` removes marks of rows that are valid again.

Next: [Storage](19-storage.md)
