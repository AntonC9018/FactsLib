# 6. Lookups

Besides its anchor, a job can read facts it finds by their properties. The examples add a list of
students and a rule that makes one ZIP for each:

```csharp
[FactKind] record Student([FactKey] int Id, string Name, string? Supervisor);
[FactKind] record Supervisor([FactKey] string Name, string Email);
[FactKind] record Submission([FactKey] int Id, int Student, DateTimeOffset SubmittedAt,
    FileContent Thesis);
[FactKind] record Package([FactKey] int Student, FileContent Zip);

record PackageInputs(Student Student, Submission Submission, Supervisor? Supervisor);
```

```csharp
var package = facts.Rule<PackageInputs>().Producing<Package>()
    .Create("package", version: 1);
package.Anchor(i => i.Student);
package.Lookup(i => i.Submission)
    .Where((i, s) => s.Student == i.Student.Id)
    .PickMaxBy(s => s.SubmittedAt);
package.Lookup(i => i.Supervisor)
    .Where((i, s) => s.Name == i.Student.Supervisor);
Package = package;
```

## Conditions

A condition compares a property with a constant or with a property of an earlier input. Several are
joined with `&&`. An expression may hold:

- `==`
- `&&`
- properties of the fact and of earlier inputs
- constants and variables
- `Facts.GetValue`

Anything else compiles but is an error when the rule is declared. For a calculated value, use a
[computed property](15-computed-properties.md). Filters of queries may also use `||`.

- Both sides must have the same type, and both or neither must be private (`Hash<T>`).
- Files are compared by their hash: `s.Thesis.Hash == i.Scan.File.Hash`.
- A missing value matches nothing. Comparing with a null constant is an error.
- Several calls of `Where` must all hold. Without any, every fact of the kind matches. This is for
  a kind with a single fact, such as settings, or for a pick from all facts, such as the newest
  template.

The C# expression is read once, when the rule is declared. The engine does the searching.

## Finding nothing

The input's type says what happens:

- `Submission`: the job is **blocked** until there is one.
- `Supervisor?`: the job runs with null.

A rule can also wait for an input that may be null, such as when another rule uses the same class:

```csharp
package.Lookup(i => i.Supervisor)
    .Where((i, s) => s.Name == i.Student.Supervisor)
    .BlockedIfMissing();
```

| Type of the input | Without `BlockedIfMissing()` | With it |
| --- | --- | --- |
| `Submission` | Waits | The same |
| `Supervisor?` | Runs with null | Waits |
| Unknown | Error when the engine opens | Waits |

The type is unknown if the class was compiled without nullable reference types. It is also unknown
if it is a type parameter `T` without the constraint `notnull` or `class`.

A required lookup cannot search with a property of an optional one. Without the optional fact it
could never find anything, so this is rejected when the engine opens.

## Finding several

The job fails, because it cannot know which fact was meant. The host's code is not called. To choose
one, declare a pick, which takes the fact with the greatest or the least value of an integer or
timestamp property. Further picks decide between the facts that tie:

```csharp
package.Lookup(i => i.Submission)
    .Where((i, s) => s.Student == i.Student.Id)
    .PickMaxBy(s => s.SubmittedAt)
    .ThenMinBy(s => s.Id);
```

- `PickMaxBy` and `PickMinBy` come first, then any number of `ThenMaxBy` and `ThenMinBy`.
- `PickBy(s => s.SubmittedAt, PickOrder.Max)` and `ThenBy` take the order as a value.
- A missing value loses to any other.
- Facts that tie in all picks still count as several.
- Enums can be used too, except those based on `ulong`.

## When it becomes stale

A lookup is checked by its answer. The job is stale when the same search would now give another
one:

| Last time | Now | Stale |
| --- | --- | --- |
| Submission 7 | Submission 8 is newer | Yes |
| Submission 7 | Submission 6 was added, which is older | No |
| No supervisor | One was recorded | Yes |
| Several | Others, but still several | No: it would fail the same way |

A property used to search counts as part of the projection of the input it comes from. If the
student gets another supervisor, that input has already changed.

## What is saved

The observation also holds the outcome, so "found nothing" can be checked later. The values searched
for are kept for reports:

| Attempt | Input | Searched for | Outcome | Version read |
| --- | --- | --- | --- | --- |
| 20 | `Submission` | 1234 | found | 31 |
| 20 | `Supervisor` | Popa Ana | nothing | |

For several matches, the attempt's error lists their keys.

Next: [Set lookups and blocking conditions](07-set-lookups.md)
