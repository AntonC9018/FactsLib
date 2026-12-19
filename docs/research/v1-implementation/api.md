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
- A key of the wrong type, as in `Retract<Pdf>(5)`, is an error at run time, not a build error.
- Declaring with attributes, where the generator registers kinds and rules, is for v2.

## Details

### Without the generator

Properties can be registered by hand. `AddProperty`, `Anchor` and `Lookup` return ids.

```csharp
var kind = facts.AddKind<Page>("Page");
PropertyId<Page, Utf8Text> pdf = kind.AddProperty<Utf8Text>("Key.Pdf", PropertyFlags.Key);
PropertyId<Page, int> number = kind.AddProperty<int>("Key.Number", PropertyFlags.Key);
PropertyId<Page, FileContent> image = kind.AddProperty<FileContent>("Image");
InputId<ClassifyInputs, Page> page = Classify.Anchor(i => i.Page).Input;

job.Inputs.Page.Key.Number                     // with the generator
job.GetInput(page).GetProperty(number)         // without it
job.GetInput(page).GetValue().Key.Number       // without it, makes the whole object
```

- A name that is the path of a member stands for that member. Any other name adds a property the
  class does not have, set through `kind.NewFact(new Page(...))`. A member that was not registered
  is an error when the engine opens.
- An id is the property's position in its kind. The generator writes the same calls behind
  `facts.Kind<Page>()` and the ids as fixed values. At startup the package checks that they match
  what the engine returned.

### Kinds without a class

Described in full in the guide's new chapter "Declaring by hand".

```csharp
FactKind page = facts.AddKind("Page");
PropertyId<Utf8Text> pdf = page.AddProperty<Utf8Text>("Pdf", PropertyFlags.Key);
PropertyId<int> number = page.AddProperty<int>("Number", PropertyFlags.Key);

Fact fact = page.NewFact();                    // Set returns nothing. Rules can still be chained
fact.Set(pdf, "ion.pdf");
fact.Set(number, 1);
changes.Record(fact);
```

The first draft missed these:

| Missing | Now |
| --- | --- |
| A key for `Retract`, `RequestRerun`, closures and so on | `page.NewKey()`, a `FactKey` |
| An empty `Rescan` does not say which kind | `Rescan(page, facts)` |
| Filters in queries | `type.Is(DocType.Title)`, joined with `&` and `\|` |
| Optional and many, which the C# types said | `ProducingOptional`, `ProducingMany`, `LookupOptional` |
| `Match`, `DependsOn`, picks | Take ids |
| Reading sets and optional inputs | `GetInputSet`, `TryGetInput` |
| Optional properties | `AddOptionalProperty<T>`, whose id is a `PropertyId<T?>` |
| What a computed property reads | `Computed("Slot", reads: [type], ...)` |
| Publishing | `new PublishOptions { File = zip }` |
| Lineage | `fact.As(page)` |

- An id without a fact type holds its kind. One converted from `PropertyId<TFact, T>` holds the
  class instead, which is enough to find the kind.
- Partition keys keep a type, which can be `int`.
- A tool cannot open a database whose declarations it does not know. It reads the SQL views.

### Text and bytes

Decided in #61 and lost from the guide until now: text is not turned into a `string` by itself. The
guide's chapter on the C interface describes the result.

- `Utf8Text` and `Bytes` are ordinary structs that say where the value is. Only their `Span`, which
  points into the engine's memory, must not outlive the chunk. Nothing is copied.
- Not a `ref struct`: `Utf8Text?` would not be allowed, `is { } name` would always be true, and
  expression trees cannot hold one, so `Facts.GetProperty` would not work in conditions.
- `T` in `AddProperty<T>` is the type that is read, with `where T : struct`, so `string` does not
  compile.
- Comparing with a `string` needs `operator ==(Utf8Text?, string?)` with
  `[OverloadResolutionPriority(1)]`, or `name == null` is ambiguous. `Set` on an optional text needs
  the same on its `string?` overload.
- Formatting implements `ISpanFormattable` and `IUtf8SpanFormattable`, so `$"{path}"` makes no
  string for the text.

### Optional lookups

`Lookup(Expression<Func<TInputs, TFact?>> input)` accepts both `i => i.Submission` and
`i => i.Supervisor` without a nullable warning. Structs need a second overload.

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

### Change sets

No call writes by itself. Changes are collected in memory and saved in one transaction:

```csharp
var changes = year.NewChangeSet();
changes.Record(new Pdf("ion.pdf", file));
changes.Retract<Pdf>("old.pdf");
changes.AddManualEntry(new Classification(page, DocType.Title, "Ion"), note: "typo");
changes.RequestRerun(rules.Classify, page, note: "bad OCR");
await changes.Save(ct);
```

`Rescan` and `WithdrawManualEntry` are on it too. `Retract` works on derived facts as well, where it
is a manual entry without content. There is no separate name for that.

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
`EnterRetraction` becomes `Retract`. Queries return `IAsyncEnumerable<T>`.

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
