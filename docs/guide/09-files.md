# 9. Files

A property of type `FileContent` describes a file: its folder, path, size, modification time and the
hash of its content. Jobs depend only on the hash, so moving a file or touching it changes nothing.
If the path is the key, a moved file is another fact. A `FileContent` cannot be constructed
directly: it comes only from `InputFile`, from `OutputFile` in a job, or from a saved fact.

## Input files

Input files stay where they are. The host declares named folders, and says where they are when it
opens a partition:

```csharp
Theses = facts.InputFolder("theses");

await using var year = await engine.OpenPartition(rules.Years, new Year(2026), new PartitionOptions
{
    Mode = PartitionMode.OpenOrCreate,
    InputFolders = { [rules.Theses] = scans },
}, ct);

using var changes = year.NewChangeSet();
changes.Record(new Pdf("ion.pdf", await year.InputFile(rules.Theses, "ion.pdf", ct)));
await changes.Save(ct);
```

Facts store the folder's name and the path inside it, so moving the folder changes a setting and no
facts.

`InputFile` hashes the file. If size and modification time are the same as last time, it reuses the
old hash. A file modified just before it is checked is always hashed, since a second change in the
same clock tick would go unnoticed. The host can also ask to hash everything, which finds edits that
kept both size and time. Do this when a rescan is meant as a full check.

`InputFile` throws an `InputFileException` if it cannot read the file. Its `OsErrorCode` is the error
code of the operating system, or null if the engine itself refused the file, for example because the
file changed while it was read.

Windows allows file names with an unpaired surrogate, which cannot be stored as UTF-8. `InputFile`
throws `InvalidTextException` for them, so a scan can catch it to skip or report the file.

## Files a job makes

Each attempt gets a folder of its own:

```csharp
public static async Task Split(Chunk<SplitInputs, Page[]> chunk, CancellationToken ct)
{
    foreach (var job in chunk.Jobs)
    {
        try
        {
            var pdf = job.Inputs.Pdf;
            var pages = new List<Page>();
            await foreach (var image in PdfImages.Read(pdf.File.OpenRead(), ct))
            {
                var number = pages.Count + 1;
                await using (var file = job.CreateFile($"{number}.png"))
                    await image.CopyToAsync(file, ct);
                pages.Add(new Page(
                    new PageKey(pdf.Path.GetValue(), number),
                    await job.OutputFile($"{number}.png", ct)));
            }
            job.Complete(pages.ToArray());
        }
        catch (InvalidDataException e)
        {
            job.Fail(e);
        }
    }
}
```

```text
theses.db
theses.db.facts/
    files/attempts/8123/1.png
    files/attempts/8123/2.png
    files/attempts/8124/1.png      a later attempt of the same job
```

A fact therefore always points to a complete file, whatever a later attempt does. Files are written
to disk before the facts that name them, and never replaced.

- A path outside the attempt's folder is an error. To output another fact's file, copy it.
- Job code sees files it can open or create, but not where the folders are.
- A new version of the rule is the only way to rename files, since names are part of the result.
- If the same inputs always give the same bytes, jobs below do not run. For a ZIP, this means fixed
  timestamps inside it.

The user should not browse this folder. [Publishing](10-publishing.md) makes one for them.

## Checking the files

Someone may edit or delete a file behind the engine's back. A check on startup reports it:

```csharp
await foreach (FileProblem file in year.QueryChangedFiles(new() { HashAll = false }, ct))
    Console.WriteLine($"{file.Path}: {file.Problem}, made by {file.Job}");
```

`HashAll` also finds edits that kept the size and time. The check only reports. For a file made by
a job, the host can [request a rerun](12-corrections.md), perhaps after asking the user. The
engine does not do it by itself, because the job may be slow. A file from a manual entry can only
be supplied again by the user. The check goes page by page, so the host can show progress or
cancel.

The engine can also tell which fact a path belongs to with `year.QueryFactsByFile(fullPath, ct)`.
A file it never recorded, such as one the user dropped in, stays unknown.

## Cleaning up

Every rerun leaves the old files behind, even when the content is the same. `DeleteUnusedFiles`
removes them:

```csharp
await engine.DeleteUnusedFiles(ct);
```

| Kept | Deleted |
| --- | --- |
| Files of current versions | Files of replaced versions |
| Files of orphaned outputs, which may return | Files of rejected and failed attempts |
| Files [held back or under a manual entry](14-collisions.md) | Files of withdrawn manual entries |
| | Files no fact names |

It runs only when the host asks, so the files of a failed job can be inspected first. It covers the
whole database and fails while any run is open. Folders of cancelled and interrupted attempts are
deleted when the next run starts. The rows in the database stay.

## A known gap

If an input file is replaced after it was recorded but before a job reads it, the result is made
from the new content and saved with the old hash. The next rescan notices the new content and the
job runs again. Only if the old file was put back in between does the wrong result stay. Copying
every input first would prevent this, but costs too much.

## What is saved

| Version | Fact | Folder | Path | Size | Modified | Hash |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 1 | `theses` | `ion.pdf` | 48210 | 09:58 | `a41f…` |

For a job's file there is no folder: the version names its attempt, and the path is inside that
attempt's folder. The modification time is the only value the engine ever updates in place. It
does so when only the time changed, so that the next check can skip hashing again.

Next: [Publishing](10-publishing.md)
