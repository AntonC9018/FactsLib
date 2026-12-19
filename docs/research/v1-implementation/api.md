# C# API changes for ticket 1

The guide and `facts.h` still show the old API. Ticket 1 updates them. The owner approved all of
this on 2026-12-19, except the details of kinds without a class, which were added afterwards.

## Decided

- `[Fact]` becomes `[FactKind]`.
- Rules are built in steps. `ProducingOptional<T>` is for an output that may be missing:

  ```csharp
  Split = facts.Rule<SplitInputs>().Producing<Page[]>().Create("split", version: 1);
  ```

- `Accessor<T>.Value` becomes `GetValue()`, since it may do work. `Value` is then free as a property
  name, so `Year(int Value)` works.
- `ExecuteAll` takes an options object, not a lambda.
- `job.Fail` accepts an exception.
- Everything that touches the database or disk is async and takes a `CancellationToken`. There is no
  sync version and no `Async` suffix.
- Queries have `Query` in their name: `QueryCurrent<T>`, `QueryJobs`, `QueryAttempts`. `Lineage`
  keeps its name.
- `Enter` and `Withdraw` become `AddManualEntry` and `WithdrawManualEntry`.
- An input folder is a typed value, not a repeated string.
- Computed properties work as a property of the class and under a name alone (agreed 2026-12-17).
- Everything in v1 works without the source generator, by declaring with the builder and reading
  with explicit ids. Tests cover this.
- A fact kind does not need a C# class.
- Declaring with attributes, where the generator registers kinds and rules, is for v2.

## Details

### Without the generator

Properties can be registered by hand. `AddProperty`, `Anchor` and `Lookup` return ids.

```csharp
var kind = facts.AddKind<Page>("Page");
PropertyId<Page, string> pdf = kind.AddProperty<string>("Key.Pdf", PropertyFlags.Key);
PropertyId<Page, int> number = kind.AddProperty<int>("Key.Number", PropertyFlags.Key);
PropertyId<Page, FileContent> image = kind.AddProperty<FileContent>("Image");
InputId<ClassifyInputs, Page> page = Classify.Anchor(i => i.Page).Input;

job.Inputs.Page.Key.Number                     // with the generator
job.GetInput(page).GetProperty(number)         // without it
job.GetInput(page).GetValue().Key.Number       // without it, makes the whole object
```

- The name is the path of a member of the class, which `Record` and `GetValue` use. A name without a
  member, or a member that was not registered, is an error when the engine opens.
- An id is the property's position in its kind. The generator writes the same calls behind
  `facts.Kind<Page>()` and the ids as fixed values. At startup the package checks that they match
  what the engine returned.

### Kinds without a class

For tools, and for data whose shape is known only at run time:

```csharp
var page = facts.AddKind("Page");
PropertyId<string> pdf = page.AddProperty<string>("Pdf", PropertyFlags.Key);
PropertyId<int> number = page.AddProperty<int>("Number", PropertyFlags.Key);

await year.Record(page.NewFact().Set(pdf, "ion.pdf").Set(number, 1), ct);

await foreach (Accessor fact in year.QueryCurrent(page, ct))
    Console.WriteLine(fact.GetProperty(number));
```

- `Accessor` has `GetProperty` but no `GetValue()`, since there is no class to build.
  `Accessor<T>` and `PropertyId<TFact, T>` convert to the forms without a fact type.
- Property names are free here: nothing has to match a member.
- Rules can use such kinds. Their inputs and conditions are then declared with ids too, since there
  is no class for a lambda:

  ```csharp
  var classify = facts.Rule().Producing(classification).Create("classify", version: 1);
  InputId pageInput = classify.Anchor("Page", page);
  InputId pdfInput = classify.Lookup("Pdf", pdfKind).Where(pdfPath, pageInput, pdf).Input;

  job.GetInput(pageInput).GetProperty(number);
  job.Complete(classification.NewFact().Set(type, DocType.Title));
  ```

- Setting a property of another kind, or leaving out a required one, is an error.

### Input folders and opening a partition

```csharp
Theses = facts.InputFolder("theses");          // InputFolder, kept next to the rules

await using var year = await engine.OpenPartition(new Year(2026), new PartitionOptions
{
    Mode = PartitionMode.OpenOrCreate,
    InputFolders = { [rules.Theses] = scans }, // InputFolder -> string, a path on this computer
}, ct);
var file = await year.InputFile(rules.Theses, "ion.pdf", ct);
```

### Recording

Each call is one transaction. Closing a partition saves nothing. `Record` and `AddManualEntry` also
take several facts of one kind and save them together.

### Running

```csharp
await run.ExecuteAll(new ExecuteAllOptions
{
    Rules =
    [
        rules.Split.RunWith(ThesisJobs.Split, chunkSize: 10),
        rules.Classify.RunWith(ThesisJobs.Classify, chunkSize: 100),
    ],
    Closure = Closure.Downstream<Pdf>("ion.pdf"),
    Progress = progress,
}, ct);
```

`Fail(Exception exception)` and `Fail(string message, Exception? exception = null)`. The message is
saved as the error, the type and stack trace as its details.

`Inputs`, `Complete` and `Fail` only use memory, so they stay synchronous. Runs and chunks are
closed with `await using`. SQLite has no async calls, so C# runs the engine's calls on a background
thread. The C functions stay blocking.

### Changed files

```csharp
await foreach (FileProblem file in year.QueryChangedFiles(new() { HashAll = false }, ct))
    Console.WriteLine($"{file.Path}: {file.Problem}");

record FileProblem(string Path, FileProblemType Problem, FactReference Fact, JobReference? Job);
enum FileProblemType { Missing = 1, Changed = 2 }
```

`Job` is null for a file of a manual entry.

### Publishing

```csharp
PublishReport report = await year.Publish(new PublishOptions<Package>
{
    File = p => p.Zip,
    Folder = outputFolder,
    EditedFiles = EditedFiles.Keep,            // or Overwrite
    CheckOnly = false,
}, ct);

record PublishedFile(string Path, PublishStatus Status, bool IsOutdated, string? Error);
enum PublishStatus { Unchanged, Added, Replaced, Deleted, Edited, NameCollision, Failed }
```

### Other names

`QueryRuns`, `QueryRunAttempts`, `QueryDrift`, `QueryManualEntries`, `QueryCollisions`.
`EnterRetraction` becomes `AddManualRetraction`. Queries return `IAsyncEnumerable<T>`.

### Computed properties

```csharp
// A property of the class. The engine calls the function, never the getter.
kind.Computed(c => c.Slot, c => MapSlot(c.Type, c.Language), version: 1);
package.Lookup(i => i.TitlePage).Where((i, c) => c.Slot == Slot.TitleRo);

// Under a name alone. The id has the same type as for an ordinary property.
PropertyId<Classification, Slot?> slot =
    kind.Computed("Slot", c => MapSlot(c.Type, c.Language), version: 1);
package.Lookup(i => i.TitlePage).Where((i, c) => Facts.GetProperty(c, slot) == Slot.TitleRo);
```
