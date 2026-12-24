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
    .PickGreatest(s => s.SubmittedAt);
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
- A missing value matches nothing.

The C# expression is read once, when the rule is declared. The engine does the searching.

## Finding nothing

The input's type says what happens:

- `Submission`: the job is **blocked** until there is one.
- `Supervisor?`: the job runs with null.

In a project without nullable reference types, such a job runs with null unless the rule calls
`BlockedIfMissing`.

A required lookup cannot search with a property of an optional one. Without the optional fact it
could never find anything, so this is rejected when the engine opens.

## Finding several

The job fails, because it cannot know which fact was meant. The host's code is not called. To choose
one, declare a pick: the greatest or the least of an integer or timestamp property. A missing value
loses to any other. Facts that tie still count as several.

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

The observation also holds the values searched for and the outcome, so "found nothing" can be
checked later:

| Attempt | Input | Searched for | Outcome | Version read |
| --- | --- | --- | --- | --- |
| 20 | `Submission` | 1234 | found | 31 |
| 20 | `Supervisor` | Popa Ana | nothing | |

For several matches, the attempt's error lists their keys.

Next: [Set lookups and blocking conditions](07-set-lookups.md)
