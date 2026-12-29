# 20. Declaring by hand

The other chapters use classes and a source generator. Neither is required: the engine itself knows
only kinds and properties, with names and numbers.

## Without the generator

`AddKind` and `AddProperty` do what the generated code behind `facts.Kind<Page>()` does:

```csharp
var kind = facts.AddKind<Page>("Page");
PropertyId<Page, string> pdf = kind.AddProperty<string>("Key.Pdf", PropertyFlags.Key);
PropertyId<Page, int> number = kind.AddProperty<int>("Key.Number", PropertyFlags.Key);
PropertyId<Page, FactFile> image = kind.AddProperty<FactFile>("Image");
InputId<ClassifyInputs, Page> page = classify.Anchor(inputs => inputs.Page);
```

These calls return builders, which only declare. Each converts to the type that is used later:

| Builder | Converts to |
| --- | --- |
| `FactKindBuilder` | `FactKind`, which makes facts and keys |
| `PartitionKeyBuilder` | `PartitionKey`, which makes keys |
| `RuleBuilder` | `Rule`, which runs jobs |
| `AnchorBuilder`, `LookupBuilder` | `InputId`, which reads the input in a job |

Store the result in a variable or property of the type on the right, as above. With `var` you keep
the builder, which methods such as `GetInput` do not accept.

```csharp
job.Inputs.Page.Key.Number                     // with the generator
job.GetInput(page).GetValue(number)            // without it
job.GetInput(page).GetValue().Key.Number       // without it, makes the whole object
```

The type matches the property itself, such as `string` or `byte[]`. Reading in place gives an
`Accessor<string>` or `Accessor<byte[]>` from `GetAccessor`.

A name that is the path of a member of the class, such as `Key.Pdf`, stands for that member.
`Record` and `GetValue` use it. A member that was not registered is an error when the engine opens,
since its value would be lost.

### Properties the class does not have

Any other name adds a property to the kind that the class does not have. This also works with the
generator:

```csharp
var builder = facts.Kind<Page>();
OptionalPropertyId<Page, string> scanner = builder.AddOptionalProperty<string>("Scanner");
FactKind<Page> kind = builder;
```

```csharp
Fact<Page> fact = kind.NewFact(new Page(key, image));
fact.Set(scanner, "Canon");
job.Complete(fact);

if (page.GetAccessor(scanner) is { } text)
    Console.WriteLine(text);
```

- `Record`, `Rescan` and `AddManualEntry` also take a `Fact<Page>`, and `RecordRange` takes
  several. `Complete` takes any number of them in place of the rule's output type.
- A plain `Page` leaves such a property missing. If it is required, that is an error.
- `GetValue()` leaves it out, since the class has no place for it.
- In conditions and projections it is read with `Facts.GetValue`, such as
  `.Where((inputs, page) => Facts.GetValue(page, scanner) == "Canon")`.

## Without a class

A kind can also have no class, for data whose shape is known only when the program runs:

```csharp
var pageBuilder = facts.AddKind("Page");
PropertyId<string> pdf = pageBuilder.AddProperty<string>("Pdf", PropertyFlags.Key);
PropertyId<int> number = pageBuilder.AddProperty<int>("Number", PropertyFlags.Key);
PropertyId<FactFile> image = pageBuilder.AddProperty<FactFile>("Image");
FactKind page = pageBuilder;

var classificationBuilder = facts.AddKind("Classification");
PropertyId<string> ofPdf = classificationBuilder.AddProperty<string>("Pdf", PropertyFlags.Key);
PropertyId<int> ofNumber = classificationBuilder.AddProperty<int>("Number", PropertyFlags.Key);
PropertyId<DocType> type = classificationBuilder.AddProperty<DocType>("Type");
OptionalPropertyId<string> name = classificationBuilder.AddOptionalProperty<string>("Name");
FactKind classification = classificationBuilder;
```

- The names are free, since nothing has to match a member.
- `AddOptionalProperty` returns an `OptionalPropertyId<T>` for a property that may be missing.
  `GetValue` and `GetAccessor` then return null.
- The engine saves only names, types and flags. Giving a kind a class later, or taking it away,
  changes nothing if these stay the same.
- A partition key can also have no class, declared with `AddPartitionKey` and filled in with
  `NewKey`:

  ```csharp
  var yearsBuilder = facts.AddPartitionKey();
  PropertyId<int> yearValue = yearsBuilder.AddProperty<int>("Year");
  PartitionKey years = yearsBuilder;
  PartitionKeyValueBuilder key = years.NewKey().Set(yearValue, 2026);
  await using var year = await engine.OpenPartition(key, new PartitionOptions(), ct);
  ```

### Facts and keys

```csharp
Fact fact = classification.NewFact();
fact.Set(ofPdf, "ion.pdf");
fact.Set(ofNumber, 1);
fact.Set(type, DocType.Title);

using var changes = year.NewChangeSet();
changes.AddManualEntry(fact);
await changes.Save(ct);
```

```csharp
FactKeyBuilder key = classification.NewKey();
key.Set(ofPdf, "ion.pdf");
key.Set(ofNumber, 1);
changes.WithdrawManualEntry(key);
```

- Every call that takes a key also takes a `FactKey` or `FactKeyBuilder`. The key knows its kind,
  so `Retract(Pdf.NewKey(...))` becomes `Retract(key)`.
- Calls without a key take the kind in place of `<T>`. So does `Rescan(page, facts)`, since an empty
  list does not say which facts to retract. `RecordRange` and `RetractRange` take lists or spans.
- `Set` takes text as an `Accessor<string>`, a `string`, or a span of characters or of UTF-8 bytes.
- `Set` is an error for a property of another kind and, on a key, for one that is not in the key.
  Passing a fact without one of its required properties is an error too.

### Reading

```csharp
await using var titles = year.QueryCurrent(classification, type.EqualTo(DocType.Title), ct);
await foreach (Accessor fact in titles)
{
    Console.WriteLine(fact.GetValue(ofNumber));
    if (fact.GetAccessor(name) is { } text)
        Console.WriteLine(text);
}
```

- `Accessor` has no `GetValue()`, since there is no class to build.
- `QueryAllCurrent(classification, ct)` returns every current fact of the kind without a filter.
- `EqualTo` makes a filter, and `IsMissing` matches a missing optional property. Files are compared
  by hash (`image.EqualTo(file.Hash)`). Filters are joined with `&` and `|`, and `!` negates one:
  `!name.IsMissing()`.
- In a [lineage](11-queries.md), `fact.As(classification)` gives the accessor.

### Rules

A rule that reads or makes a kind without a class declares all its inputs and outputs with ids:

```csharp
var classify = facts.Rule().Producing(classification).Create("classify", version: 1);
InputId pageInput = classify.Anchor("Page", page);

var attribute = facts.Rule().ProducingMany(owner).Create("attribute", version: 1);
InputId pdfInput = attribute.Anchor("Pdf", pdfKind).InvalidatedWhenAnyOfTheseChange(path);
InputSetId pages = attribute.LookupSet("Pages", page)
    .Where(pdfInput, [(pdf, path)])
    .InvalidatedWhenAnyOfTheseChange(pdf, number)
    .BlockedIfEmpty();
InputSetId classifications = attribute.LookupSet("Classifications", classification)
    .Match(pages, [(ofPdf, pdf), (ofNumber, number)], match => match.BlockedIfUnmatched())
    .InvalidatedWhenAnyOfTheseChange(type, name);
```

`Where` and `Match` take an earlier input and a list of comparisons. In each, the property of the
fact to find comes first: `Where(pdfInput, [(pdf, path)])` means that its `pdf` equals `path` of the
input `pdfInput`. If a comparison is not for equality, name the operation in all of them:

```csharp
.Where(pageInput, [(ofPdf, Comparison.Equal, pdf), (ofNumber, Comparison.NotEqual, number)])
```

`Where(type.EqualTo(DocType.Title))` compares with a constant. It takes a filter, but not one with
`|`, and `!` only on a single comparison. All conditions must hold.

Checking a property of the earlier input for null, without also comparing it for equality, needs
classes.

[Picks](06-lookups.md) take an id too: `PickMaxBy(submittedAt)`.

The types of the classes normally say how many facts there are. Here the calls do:

| With classes | Without |
| --- | --- |
| `Producing<Page>` | `Producing(page)` |
| `ProducingOptional<Page>` | `ProducingOptional(page)` |
| `ProducingMany<Page>` | `ProducingMany(page)` |
| A type with several outputs | Several of these calls |
| `Lookup(inputs => inputs.Submission)` | `Lookup("Submission", submission)` |
| `Lookup(inputs => inputs.Supervisor)`, with a nullable type | `LookupOptional("Supervisor", supervisor)` |

```csharp
static void Classify(Job job)
{
    Accessor page = job.GetInput(pageInput);
    Fact result = classification.NewFact();
    result.Set(ofPdf, page.GetAccessor(pdf));   // text stays UTF-8
    result.Set(ofNumber, page.GetValue(number));
    result.Set(type, DocType.Other);
    job.Complete(result);
}
```

- `job.GetInputSet(pages)` reads a set, whose id is an `InputSetId`, and
  `job.TryGetInput(supervisorInput, out var supervisor)` an input that may be missing. `GetInput` is
  an error if nothing was found.
- `Complete` takes any number of facts, of all the rule's output kinds together.
- A kind with a class can be used in such a rule too. Its ids convert to the ones without a class.

### Computed properties and publishing

A [computed property](15-computed-properties.md) lists what its function reads. Reading anything
else is an error:

```csharp
OptionalPropertyId<Slot> slot = classificationBuilder.Computed("Slot", reads: [type],
    c => MapSlot(c.GetValue(type)), version: 1);
```

An [output folder](10-publishing.md) takes the ids of the files:

```csharp
OutputFolder documents = facts.OutputFolder("documents", folder =>
{
    folder.Add(zip);
    folder.Add(letter);                        // optional, so some facts publish no letter
});
```

The facts in the result are `Accessor` objects, which read a property by its id:
`file.Facts[0].GetValue(student)`.

## Tools that do not know the declarations

The engine needs all declarations to open a database. A program that only wants to look at one
reads the [views](19-storage.md) with SQL.

Next: [The C interface](21-c-interface.md)
