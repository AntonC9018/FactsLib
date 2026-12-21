# 2. Facts

A fact is one piece of data with a kind and a key, such as the classification of page 2 of
`ion.pdf`. Its value may change over time.

## Declaring

Fact kinds are plain classes or structs. `[FactKey]` marks the properties that identify a fact.

```csharp
[FactKind] record Pdf([FactKey] string Path, FileContent File);
[FactKind] record Page([FactKey] PageKey Key, FileContent Image);
[FactKind] record Classification([FactKey] PageKey Page, DocType Type, string? Name);
[FactKind] record PageOwner([FactKey] PageKey Page, string Student);

record struct PageKey(string Pdf, int Number);
enum DocType { Title = 1, Other = 2, Useless = 3 }
record struct Year(int Value);
```

```csharp
facts.Kind<Pdf>();
facts.Kind<Page>();
```

Declaring a kind again returns the same one, so every class with rules can declare the kinds it
uses.

The key cannot change: another key is another fact. Do not put a value that may be corrected later,
such as a student's name, in the key.

## Properties

| Type | Notes |
| --- | --- |
| Integer | Also enums |
| Timestamp | An instant in UTC, in steps of 100 ns. An offset is not kept |
| Text | Compared exactly as given |
| Bytes, boolean | A C# `Guid` is 16 bytes, in the order of its text form |
| File content | See [Files](09-files.md) |

There are no floating-point properties. Store them as text or bytes.

A property such as `string?` may be missing, which is different from empty text. A key property
cannot be missing.

Text is never changed or normalized. "ț" written as one character and as two are different values,
so bring text to one form before recording it.

## Fingerprints

For each property the engine saves a **fingerprint**, which it uses to compare values: the value
itself if it is shorter than 32 bytes, otherwise its BLAKE3 hash. Equal values have equal
fingerprints, whatever the fact kind.

A long value is also saved in full, because jobs read their inputs from the engine. The C# type can
change that:

| Type | Saved | A job can read |
| --- | --- | --- |
| `string` | The fingerprint, and a long value in full | `Accessor<string>` |
| `Fingerprint<string>` | The fingerprint | The fingerprint |
| `Hash<string>` (private) | Always a hash, even of a short value | The hash |

`byte[]` works in the same way and reads in place as `Accessor<byte[]>`. Large content can be
hashed in parts and never stored.

## Recording

Facts from outside, such as files or settings, are **input facts**. The host collects what changed
in a **change set** and saves it:

```csharp
// Only what changed.
using var changes = year.NewChangeSet();
changes.Record(new Pdf("ion.pdf", await year.InputFile(rules.Theses, "ion.pdf", ct)));
changes.Retract(Pdf.NewKey("old.pdf"));
await changes.Save(ct);
```

```csharp
// Everything in the folder: PDFs that are gone are retracted.
var pdfs = new List<Pdf>();
foreach (var path in Directory.EnumerateFiles(scans, "*.pdf"))
{
    var name = Path.GetFileName(path);
    pdfs.Add(new Pdf(name, await year.InputFile(rules.Theses, name, ct)));
}
using var changes = year.NewChangeSet();
changes.Rescan(pdfs);
await changes.Save(ct);
```

Both ways lead to the same result. A rescan covers one fact kind in one partition, and also catches
changes the host missed while it was not running.

- Adding to a change set only uses memory. `Save` writes everything in one transaction, or nothing
  if it fails. What is never saved is lost.
- A change set can hold facts of several kinds, [corrections and rerun
  requests](12-corrections.md). Queries do not see it until it is saved.
- The changes apply in the order they were added. If several concern the same fact, the last one
  counts, and at most one version is saved.
- `RecordRange` and `RetractRange` take lists or spans of facts or keys of one kind.
- `Save` returns how many facts were added, changed, retracted and unchanged. It can be tried again
  after an error, but a saved change set cannot be used any more.
- Keys come from the generated `NewKey`, as in `Pdf.NewKey("old.pdf")`, so the compiler checks both
  the kind and the key's type.

If some of a source could not be read, record what was read instead of rescanning, since a rescan
would retract the rest.

A source without stable keys, such as rows of a workbook, needs the host to decide first which row
continues which fact.

Facts that rules make are **derived facts**. A fact kind holds only input facts or only derived
ones.

## What is saved

Every change adds a **fact version**. Versions are never changed afterwards. After `ion.pdf` was
recorded and later replaced, the table of `Pdf` holds:

| Version | Fact | Path | File hash | Current | Recorded |
| --- | --- | --- | --- | --- | --- |
| 1 | 1 | `ion.pdf` | `a41f…` | no | 10:02 |
| 9 | 1 | `ion.pdf` | `77c0…` | yes | 14:30 |

- A fact's id is the id of its first version, so both rows have fact 1.
- Version ids are counted across the whole database, not for each kind.
- Recording an input fact with the same values adds nothing.
- Each version stores its time, and the attempt or run it was saved through, if any.
- Recording the same values with a new note adds nothing either.
- A version can carry a note, such as why it was entered. Notes never make anything stale.

Next: [Rules and jobs](03-rules-and-jobs.md)
