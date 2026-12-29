# 10. Publishing

Publishing makes a folder for the user match the files of the current facts. Such an **output
folder** is declared once, with the files that go into it:

```csharp
Packages = facts.Kind<Package>();              // FactKind<Package>
Reviews = facts.Kind<Review>();
Documents = facts.OutputFolder("documents", folder =>
{
    folder.Add(Packages, p => p.Zip);
    folder.Add(Reviews, r => r.Pdf);
});
```

Each partition gives it a path, and `Publish` fills it:

```csharp
await using var year = await engine.OpenPartition(rules.Years, new Year(2026), new PartitionOptions
{
    OutputFolders =
    {
        [rules.Documents] = @"D:\2026\documents",
    },
}, ct);

using var result = await year.Publish(rules.Documents, new PublishOptions
{
    EditedFiles = EditedFiles.Keep,            // or Overwrite
    Hashing = FileHashing.IfSizeOrTimeChanged, // or Always
    DryRun = false,
}, ct);
foreach (var file in result.Files)
    Console.WriteLine($"{file.Path}: {file.Status}");
```

These are the defaults of the options.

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

- `folder.Add((Package p) => p.Zip)` finds the kind by its class. `Add` also takes the
  [id of a property](20-declaring-by-hand.md#computed-properties-and-publishing).
- Only files that jobs wrote can be published, so a kind that no rule outputs is an error when the
  engine opens. A [manual entry](12-corrections.md) of an output is published like the output.
- A fact whose file is null publishes nothing.
- The folder is created if it is missing. Publishing without a path for it is an error.
- An output folder must be apart from the folder with the engine's files, and from every input and
  output folder of the partitions that are open. Otherwise `OpenPartition` throws.

## What happens to each file

| Status | In the folder | What publishing does |
| --- | --- | --- |
| `Unchanged` | The current content | Leaves it |
| `Added` | Missing | Copies it in |
| `Replaced` | The content of an older version | Replaces it |
| `Overwritten` | Edited by the user, with `EditedFiles.Overwrite` | Replaces it |
| `Deleted` | A file that no current fact has | Deletes it |
| `Edited` | Edited by the user | Leaves it |
| `NameCollision` | A file whose name several facts have | See below |
| `Failed` | A file that cannot be copied or deleted | Continues with the others |
| Not reported | Added by the user | Leaves it |

A file counts as unedited if a version of a fact had that name and that content. Everything else
belongs to the user:

- `Overwrite` replaces an edited file with that of the current fact. It never deletes one. An edited
  file that no current fact has always stays, and is reported as `Edited` without facts.
- For an edited file, the host decides: record it as a [manual entry](12-corrections.md), or publish
  again with `Overwrite`. An edited file never becomes a manual entry by itself.
- `year.QueryFactsByFile(fullPath, ct)` finds the facts of a file in an output folder by its name,
  so it also works for an edited one.
- Folders that become empty are deleted if files were published to them. The output folder itself
  stays.

`DryRun` returns the same result without changing anything.

### Name collisions

If two facts have files with the same name, ignoring case, neither is published, even if the
contents are the same. An unedited file that is already there is deleted, and an edited one stays,
even with `Overwrite`. The same happens if the name of one file is the folder of another, such as
`reviews` and `reviews/ion.pdf`.

A file that another partition or another fact kind published to the same folder is a name collision
too, and stays, unless a fact here had a file with the same name and content. Give each partition its
own folder to avoid this.

### Failures

A file can fail because another program has it open, because something of the user is where it
belongs, such as a folder with that name, or because the engine's own copy is lost or changed. If
there was an older copy, it stays, even if the fact's file has another name now. It goes only if a
file or folder that is published now needs its name:

```csharp
if (file.Error.TryGetValue(out var error))
    Console.WriteLine($"{file.Path}: {error.Message}");
```

The error also has the `OsErrorCode`, if the operating system reported one.

`DeleteUnusedFiles` can delete older files that `Publish` still copies, if a newer version was saved
in the meantime. They fail too, and publishing again copies the new ones.

`Publish` itself throws only if it can do nothing: the output folder cannot be created or read, or
the whole folder with the engine's files is gone.

If the name of a fact's file changes only in case, the file on disk gets the new name. On systems
that ignore case, a folder keeps the name that it has.

A link to a file counts as edited, and overwriting replaces the link, not the file that it points
to. Files are not published into a folder that is a link, so they fail. The output folder itself can
be one.

## The facts of a file

`file.Facts` has the current facts with a file of that name: one, several if their names collide, or
none if the file was deleted. They can be of different kinds:

```csharp
foreach (var fact in file.Facts)
{
    if (fact.TryAs<Package>(out var package))
        Console.WriteLine(package.Student);
    else
        Console.WriteLine(fact.As<Review>().Reviewer);   // throws for a fact of another kind
}
```

A file is published even if something that its facts depend on changed since. `file.Freshness`
tells:

| Property | True if |
| --- | --- |
| `JobMayRun` | The job that output a fact is [stale or potentially affected](05-staleness.md) |
| `IsOutdatedManualEntry` | A fact is an [outdated manual entry][outdated] |
| `IsUpToDate` | Neither |

[outdated]: 12-corrections.md#when-the-job-changes-its-mind

The facts can be read until the result is disposed, or the engine is. The build warns if you never
dispose it. The paths, statuses and errors can still be read afterwards.

## Crashes

Each copy is written next to its target and then renamed over it, so the user never sees half a
file. Publishing again finishes what a crash or a cancelled publish left undone.

Publishing is allowed during a run, and covers what was saved so far. Two calls for the same folder
run one after the other.

Copies keep the modification time. By default, a file with the recorded size and time counts as
unchanged, and only others are hashed. That includes the engine's own copy, which is looked at only
when it is copied. `FileHashing.Always` hashes every file. On a file system that supports it, copies
share their content with the original.

## What is saved

Nothing. The versions already hold every name and hash, and the database remembers neither the
folder nor what was published to it.

Next: [Queries](11-queries.md)
