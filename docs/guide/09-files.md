# 9. Files

A property of type `FactFile` describes a file: its folder, path, size, modification time and the
hash of its content. Jobs depend only on the hash, so moving a file or touching it changes nothing.
If the path is the key, a moved file is another fact. A `FactFile` cannot be constructed
directly: it comes only from `InputFile`, from a file that a job or a change set wrote, or from a
saved fact. `OpenRead` opens it.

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

`InputFile` hashes the file, unless a current fact has it with the same size and modification time:
then it reuses that hash. A file that was modified less than two seconds before it was hashed is
hashed again next time, since a second change in the same clock tick would go unnoticed. To find
edits that kept both size and time, ask for it. Do this when a rescan is meant as a full check:

```csharp
var options = new InputFileOptions
{
    Hashing = FileHashing.Always,
};
var file = await year.InputFile(rules.Theses, "ion.pdf", options, ct);
```

If only the time changed, `Save` updates it in the saved fact and counts the fact as unchanged.

`InputFile` throws an `InputFileException` if it cannot read the file. Its `OsErrorCode` is the
error code of the operating system. It has no value if the engine itself refused the file, for
example because the file changed while it was read.

Windows allows file names with an unpaired surrogate, which cannot be stored as UTF-8. `InputFile`
throws `InvalidTextException` for them, so a scan can catch it to skip or report the file.

## Files a job makes

`CreateFile` starts a new file. Write to its `Stream`, then call `Complete`: it closes the stream,
forces the file to disk and returns the `FactFile` for the output. A writer that is disposed without
`Complete`, for example because of an exception, deletes its file. `Complete` fails if a write to the
stream was not awaited, since those bytes could be lost.

`CreateFile` only waits for the disk, like `File.Create`, so it is not async. The run checks the
files folder in the database before that, when it finds the jobs of a rule. It does so only for
rules that output a kind with a file, so jobs of other rules cannot create files.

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
                await using FactFileWriter writer = job.CreateFile($"{number}.png");
                await image.CopyToAsync(writer.Stream, ct);
                var key = new PageKey(pdf.Path.GetValue(), number);
                pages.Add(new Page(key, await writer.Complete(ct)));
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

Each attempt gets a folder of its own, and each file in it an index before its name:

```text
theses.db
theses.db.facts/
    attempts/8123/0_1.png
    attempts/8123/1_2.png
    attempts/8124/0_1.png          a later attempt of the same job
```

A fact therefore always points to a complete file, whatever a later attempt does. Files are written
to disk before the facts that name them, and never replaced.

- A name can have folders, such as `pages/1.png`. It must be allowed on every system, so `a?.png`
  and `NUL.txt` are errors everywhere.
- A job cannot use a name twice, ignoring case.
- Several outputs of a job can have the same file. A file of anything else is an error: copy it with
  `job.CopyFile(file, name, ct)`. Where the file system can, the copy takes no extra space.
- Job code sees files it can open or create, but not where the folders are.
- A new version of the rule is the only way to rename files, since names are part of the result.
- If the same inputs always give the same bytes, jobs below do not run. For a ZIP, this means fixed
  timestamps inside it.

The user should not browse this folder. [Publishing](10-publishing.md) makes one for them.

## Files of manual entries

A change set writes files in the same way, for its [manual entries](12-corrections.md). Its
`FileSet` creates them:

```csharp
using var changes = year.NewChangeSet();
FileSet files = await changes.GetFileSet(ct);
await using FactFileWriter writer = files.CreateFile("Popescu Ion.zip");
await edited.CopyToAsync(writer.Stream, ct);
FactFile zip = await writer.Complete(ct);
changes.AddManualEntry(new Package(student, zip), note: "edited");
await changes.Save(ct);
```

The first `GetFileSet` uses the database, to give the change set a folder of its own, such as
`manual/8207`. Later calls return the same object right away, so there is no need to pass it around.
If the first call fails or is cancelled, it can be tried again.

`files.CopyFile(file, name, ct)` copies the file of another fact. The first file above is
`manual/8207/0_Popescu Ion.zip`. The `FileSet` belongs to the change set and is not disposed itself.
Disposing the change set deletes the files that no saved entry has. If `Save` fails, they stay until
then, so it can be tried again. Unlike a job, a change set can use a name several times.

## Where the files are

By default, files are in the folder next to the database. `DatabaseOptions.FilesFolder` chooses
another one, for example on a larger disk. The path is not saved, so give it each time.

The database and its folder have the same random id, so that files of one database are never taken
for those of another. If the folder is missing or belongs to another database, `Open` asks the host:

```csharp
OnFilesFolderMissing = async (files, ct) =>
{
    string? folder = await AskWhereTheFilesAre(files.Folder);
    if (folder is not null)
        await files.UseFolder(folder, ct);
    else
        await files.CreateFolder(ct);
},
```

`UseFolder` takes only the folder of this database. `CreateFolder` makes an empty one with a new id.
The facts stay, and [checking](#checking-the-files) reports their files as missing. It does not
replace the folder of another database: for that, move the old folder away or set `FilesFolder`.

- When you copy a database, copy its folder too. Two databases must not share one.
- A database in memory has a temporary folder, which is deleted when the engine closes. If the
  process crashes, the folder stays in the temporary folder of the system.
- The locks are always next to the database.

## Checking the files

Someone may edit or delete a file behind the engine's back. A check on startup reports it:

```csharp
var options = new ChangedFilesOptions
{
    Hashing = FileHashing.IfSizeOrTimeChanged,
};
await foreach (FileProblem file in year.QueryChangedFiles(options, ct))
    Console.WriteLine($"{file.FullPath}: {file.Problem}, made by {file.Job}");
```

It goes through the files of all current facts. `Job` is null for an input file and for one of a
manual entry. `FileHashing.Always` also finds edits that kept the size and time. Without a problem, the
check changes at most the saved time of a file.

For an input file, record it again or retract its fact. For a file made by a job, the host can
[request a rerun](12-corrections.md), perhaps after asking the user. The engine does not do it by
itself, because the job may be slow. A file from a manual entry can only be supplied again by the
user. The check goes page by page, so other calls can run meanwhile, and it can be cancelled.

`ChangedFilesOptions.Progress` takes an `IProgress<FileCheckProgress>` and reports the files checked
so far, and how many there are. They are counted once, before the first one, and other calls wait
for that: about a quarter of a second for 100,000 files. If facts are saved during the check, the
two can end up slightly different.

The engine can also tell which facts have a file with `year.QueryFactsByFile(fullPath, ct)`. It
returns objects of their classes, or an `Accessor` for a kind without a class. A file it never
recorded, such as one the user dropped in, stays unknown. For a file in an [output
folder](10-publishing.md), it finds the facts that publish a file with that name.

## Cleaning up

Every rerun leaves the old files behind, even when the content is the same. `DeleteUnusedFiles`
removes them:

```csharp
DeletedFiles deleted = await engine.DeleteUnusedFiles(ct);
Console.WriteLine($"Deleted {deleted.DeletedCount} files, {deleted.DeletedBytes} bytes");
foreach (NotDeletedFile file in deleted.NotDeleted)
    Console.WriteLine($"Not deleted: {file.Path}: {file.Error}");
```

| Kept | Deleted |
| --- | --- |
| Files of current versions | Files of replaced versions |
| Files of orphaned outputs, which may return | Files of rejected and failed attempts |
| Files [held back or under a manual entry](14-collisions.md) | Files of withdrawn manual entries |
| Files of open change sets | Files no fact names, such as after a crash |

It runs only when the host asks, so the files of a failed job can be inspected first. It covers the
whole database and fails while any run is open. A file that cannot be deleted, such as one that is
open on Windows, is in `NotDeleted` and stays for the next time. Folders of cancelled and interrupted attempts are deleted
when the next run of the partition starts. The rows in the database stay.

## A known gap

If an input file is replaced after it was recorded but before a job reads it, the result is made
from the new content and saved with the old hash. The next rescan notices the new content and the
job runs again. Only if the old file was put back in between does the wrong result stay. Copying
every input first would prevent this, but costs too much.

## What is saved

| Version | Fact | Folder | Path | Size | Modified | Hash |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 1 | `theses` | `ion.pdf` | 48210 | 09:58 | `a41f…` |

For a written file there is no folder. The version has the number of the attempt or change set
instead, the index of the file in it, and the name without the index. The modification time, and
whether to hash the file again anyway, are the only values that the engine ever updates in place. It
does so when only the time changed, so that the next check can skip hashing again.

Next: [Publishing](10-publishing.md)
