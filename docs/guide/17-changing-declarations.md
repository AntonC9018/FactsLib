# 17. Changing the declarations

The engine saves the declarations and compares them with the code's when it opens:

```csharp
var options = new DatabaseOptions { Path = "theses.db" };
await using var engine = await facts.Open(options, new OpenHandlers
{
    OnMigrationNeeded = (migration, ct) => migration.Migrate(ct),
    OnFilesFolderMissing = (files, ct) => throw new DirectoryNotFoundException(files.Folder),
}, ct);
```

If they differ, `Open` calls `OnMigrationNeeded`, which could also make a backup first or ask the
user. If it does not call `Migrate`, `Open` fails. `Migrate` runs in one transaction and refuses to
start while any partition has an open run. A new database gets its tables without a question. The
other handler is about [the files](09-files.md#where-the-files-are).

## Two versions

| Version | Raised by | When |
| --- | --- | --- |
| Implementation | You, in `version:` | The code of a job or computed property changed |
| Declaration | `Migrate` | What a rule reads or outputs, or how a property is computed, changed |

For a rule, either one makes all its jobs stale. Jobs below run only if the results differ.

[Blocking conditions](07-set-lookups.md) are not saved, so changing one needs no `Migrate`.

## What can change

| Change | Effect |
| --- | --- |
| Add a fact kind or a rule | Nothing else is touched |
| Add a property | Old versions read it as missing, and jobs that read the whole fact stay up to date |
| Change the order of fact kinds | `Migrate` renames tables. No facts are copied |
| Change the order of properties, or add one before others | `Migrate` renames columns, and hashes every version of the kind again |
| Add, change or remove a computed property | Jobs whose answer changes are stale |
| Change what a rule reads or outputs, or the order in which it declares that | Its jobs run again |
| Remove a rule | Its jobs are [orphaned](08-removal.md). Adding it back makes their results current again |
| Rename a rule | Counts as removing one and adding another, so its jobs run again |
| Move a rule's anchor to another kind | The old jobs are orphaned |
| Any other change to a fact kind | Not supported in v1: `Migrate` refuses it |

To fill in a new property of existing facts, raise the version of the rules that output it, or
rescan if it belongs to an input fact.

## What is saved

Every version of a rule's declaration. An observation's columns are read according to the
declaration its attempt ran with, so old ones are still needed.

Next: [Damaged data](18-damaged-data.md)
