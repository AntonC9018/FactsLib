# 20. Declaring by hand

The other chapters use classes and a source generator. Neither is required: the engine itself knows
only kinds and properties, with names and numbers.

## Without the generator

`AddKind` and `AddProperty` do what the generated code behind `facts.Kind<Page>()` does:

```csharp
var kind = facts.AddKind<Page>("Page");
PropertyId<Page, string> pdf = kind.AddProperty<string>("Key.Pdf", PropertyFlags.Key);
PropertyId<Page, int> number = kind.AddProperty<int>("Key.Number", PropertyFlags.Key);
PropertyId<Page, FileContent> image = kind.AddProperty<FileContent>("Image");
InputId<ClassifyInputs, Page> page = Classify.Anchor(i => i.Page).Input;
```

```csharp
job.Inputs.Page.Key.Number                     // with the generator
job.GetInput(page).GetProperty(number)         // without it
job.GetInput(page).GetValue().Key.Number       // without it, makes the whole object
```

A name that is the path of a member of the class, such as `Key.Pdf`, stands for that member.
`Record` and `GetValue` use it. A member that was not registered is an error when the engine opens,
since its value would be lost.

### Properties the class does not have

Any other name adds a property to the kind that the class does not have. This also works with the
generator:

```csharp
var kind = facts.Kind<Page>();
PropertyId<Page, string> scanner = kind.AddProperty<string>("Scanner", PropertyFlags.Optional);
```

```csharp
Fact<Page> fact = kind.NewFact(new Page(key, image));
fact.Set(scanner, "Canon");
job.Complete(fact);

if (page.TryGetProperty(scanner, out var text))
    Console.WriteLine(text);
```

- `Record`, `Rescan` and `AddManualEntry` also take a `Fact<Page>`. `Complete` takes any number of
  them in place of the rule's output type.
- A plain `Page` leaves such a property missing. If it is required, that is an error.
- `GetValue()` leaves it out, since the class has no place for it.
- In conditions and projections it is read with `Facts.GetProperty(p, scanner)`.

## Without a class

A kind can also have no class, for data whose shape is known only when the program runs:

```csharp
FactKind page = facts.AddKind("Page");
PropertyId<string> pdf = page.AddProperty<string>("Pdf", PropertyFlags.Key);
PropertyId<int> number = page.AddProperty<int>("Number", PropertyFlags.Key);
PropertyId<FileContent> image = page.AddProperty<FileContent>("Image");

FactKind classification = facts.AddKind("Classification");
PropertyId<string> ofPdf = classification.AddProperty<string>("Pdf", PropertyFlags.Key);
PropertyId<int> ofNumber = classification.AddProperty<int>("Number", PropertyFlags.Key);
PropertyId<DocType> type = classification.AddProperty<DocType>("Type");
PropertyId<string> name = classification.AddProperty<string>("Name", PropertyFlags.Optional);
```

- The names are free, since nothing has to match a member.
- An `int?` property may be missing without the flag. Text needs it, because C# does not keep the
  difference between `string` and `string?` at run time.
- The engine saves only names, types and flags. Giving a kind a class later, or taking it away,
  changes nothing if these stay the same.
- A partition key always has a type, which can be as simple as `int`.

### Facts and keys

```csharp
Fact fact = classification.NewFact();
fact.Set(ofPdf, "ion.pdf");
fact.Set(ofNumber, 1);
fact.Set(type, DocType.Title);

var changes = year.NewChangeSet();
changes.AddManualEntry(fact);
await changes.Save(ct);
```

```csharp

FactKey key = classification.NewKey();
key.Set(ofPdf, "ion.pdf");
key.Set(ofNumber, 1);
changes.WithdrawManualEntry(key);
```

- Every call that takes a key also takes a `FactKey`. The key knows its kind, so `Retract<Pdf>(...)`
  becomes `Retract(key)`.
- Calls without a key take the kind in place of `<T>`. So does `Rescan(page, facts)`, since an empty
  list does not say which facts to retract.
- `Set` is an error for a property of another kind and, on a key, for one that is not in the key.
  Passing a fact without one of its required properties is an error too.

### Reading

```csharp
await foreach (Accessor fact in year.QueryCurrent(classification, type.Is(DocType.Title), ct))
{
    Console.WriteLine(fact.GetProperty(ofNumber));
    if (fact.TryGetProperty(name, out var text))
        Console.WriteLine(text);
}
```

- `Accessor` has no `GetValue()`, since there is no class to build.
- `GetProperty` is an error for a missing value, unless the type is one like `int?`, which gives
  null.
- `Is` makes a filter. Filters are joined with `&` and `|`.
- In a [lineage](11-queries.md), `fact.As(classification)` gives the accessor.

### Rules

A rule that reads or makes a kind without a class declares all its inputs and outputs with ids:

```csharp
Rule classify = facts.Rule().Producing(classification).Create("classify", version: 1);
InputId pageInput = classify.Anchor("Page", page).Input;

Rule attribute = facts.Rule().ProducingMany(owner).Create("attribute", version: 1);
InputId pdfInput = attribute.Anchor("Pdf", pdfKind).DependsOn(path).Input;
InputId pages = attribute.LookupSet("Pages", page)
    .Where(pdf, pdfInput, path)
    .DependsOn(pdf, number)
    .BlockedIfEmpty()
    .Input;
InputId classifications = attribute.LookupSet("Classifications", classification)
    .Match(pages)
    .DependsOn(type, name)
    .BlockedIfUnmatched()
    .Input;
```

`Where(pdf, pdfInput, path)` means that `pdf` of the fact to find equals `path` of the input
`pdfInput`. `Where(type, DocType.Title)` compares with a constant. All conditions must hold.

The types of the classes normally say how many facts there are. Here the calls do:

| With classes | Without |
| --- | --- |
| `Producing<Page>` | `Producing(page)` |
| `ProducingOptional<Page>` | `ProducingOptional(page)` |
| `Producing<Page[]>` | `ProducingMany(page)` |
| A type with several outputs | Several of these calls |
| `Lookup(i => i.Submission)` | `Lookup("Submission", submission)` |
| The same, with a nullable type | `LookupOptional("Supervisor", supervisor)` |

`Match(pages)` compares the keys of both kinds property by property, in the order they were
declared. If a fact holds the key elsewhere, name the properties: `Match(pages, ofPdf, ofNumber)`.

```csharp
static void Classify(Job job)
{
    Accessor page = job.GetInput(pageInput);
    Fact result = classification.NewFact();
    result.Set(ofPdf, page.GetProperty(pdf).ToString());
    result.Set(ofNumber, page.GetProperty(number));
    result.Set(type, DocType.Other);
    job.Complete(result);
}
```

- `job.GetInputSet(pages)` reads a set, and `job.TryGetInput(supervisorInput, out var supervisor)`
  an optional input. Using the wrong one of the three is an error.
- `Complete` takes any number of facts, of all the rule's output kinds together.
- A kind with a class can be used in such a rule too. Its ids convert to the ones without a class.

### Computed properties and publishing

A [computed property](15-computed-properties.md) lists what its function reads. Reading anything
else is an error:

```csharp
PropertyId<Slot?> slot = classification.Computed("Slot", reads: [type],
    c => MapSlot(c.GetProperty(type)), version: 1);
```

[Publishing](10-publishing.md) takes the id of the file: `new PublishOptions { File = zip }`.

## Tools that do not know the declarations

The engine needs all declarations to open a database. A program that only wants to look at one
reads the [views](19-storage.md) with SQL.

Next: [The C interface](21-c-interface.md)
