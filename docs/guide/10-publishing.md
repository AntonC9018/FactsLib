# 10. Publishing

Publishing makes a folder for the user match the files of the current facts:

```csharp
PublishReport report = await year.Publish(new PublishOptions<Package>
{
    File = p => p.Zip,
    Folder = outputFolder,
    EditedFiles = EditedFiles.Keep,            // or Overwrite
    CheckOnly = false,
}, ct);
foreach (var file in report.Files)
    Console.WriteLine($"{file.Path}: {file.Status}");
```

```mermaid
graph LR
    subgraph internal [theses.db.facts]
        a[attempts/8123/0_Popescu Ion.zip]
        b[attempts/8200/0_Popescu Ion.zip: current]
    end
    subgraph published [Output folder]
        c[Popescu Ion.zip]
        d[notes.txt: added by the user]
    end
    b -- copy --> c
```

## What happens to each file

| Status | In the folder | What publishing does |
| --- | --- | --- |
| `Unchanged` | The current content | Leaves it |
| `Added` | Missing | Copies it in |
| `Replaced` | The content of an older version | Replaces it |
| `Deleted` | A file whose fact is no longer current | Deletes it |
| `Edited` | Edited by the user | Leaves it and reports it |
| `NameCollision` | Whatever is there, when two current facts have the same file name | See below |
| `Failed` | A file that cannot be written | Reports it and continues with the others |
| Not reported | Added by the user | Leaves it |

A file is replaced or deleted only if some version recorded that name with that content. Everything
else belongs to the user.

For an edited file, the host decides: record it as a [manual entry](12-corrections.md), or publish
again with `EditedFiles.Overwrite`. An edited file never becomes a manual entry by itself.

- A file whose job is stale is published, and reported with `IsOutdated`.
- If two current facts have the same file name, ignoring case, neither is published, and both are
  reported. An unedited file already there is removed.
- `CheckOnly` gives the same report without changing anything. Only these two find edits, since
  only then is the folder known.

The folder cannot overlap with an input folder or the engine's own folder.

## Crashes

Each copy is written next to its target and then renamed over it, so the user never sees half a
file. Publishing again finishes what a crash left undone.

Publishing is allowed during a run, and covers what was saved so far. It can be cancelled.

Copies keep the modification time, so only files whose size or time differ are hashed. On a file
system that supports it, copies share their content with the original.

## What is saved

Nothing. The versions already hold every name and hash, and the engine does not remember the folder.

Next: [Queries](11-queries.md)
