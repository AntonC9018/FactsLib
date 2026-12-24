# 14. Collisions

Two jobs may output the same fact. Say `ivanov.pdf` and `ivanov_v2.pdf` both contain a title page
of student 1234, and a rule outputs `Title(1234)` for each. This is a **collision**. It is not an
error, and makes nothing run again.

## Who wins

Each job keeps its own version, its **candidate**. The job that joined first is the **holder**, and
its version counts. The others are held back.

```mermaid
graph LR
    a([title from ivanov.pdf]) --> ca["Title 1234: holder"]
    b([title from ivanov_v2.pdf]) --> cb["Title 1234: held back"]
    ca --> consumer([package])
```

A job that runs again keeps its place, so a rerun never changes the holder. A job loses its place
when it stops making the fact, or when its anchor is gone. If it returns, it joins last:

| What happens | Holder |
| --- | --- |
| `ivanov.pdf` is recorded, then `ivanov_v2.pdf` | `ivanov.pdf` |
| `ivanov.pdf` is removed | `ivanov_v2.pdf` |
| `ivanov.pdf` is back | Still `ivanov_v2.pdf` |

- A [manual entry](12-corrections.md) ranks above all candidates.
- Only the holder's job can block the jobs that read the fact.
- Lookups see only the version that counts, so a collision is never "several matches".

To always prefer one source, do not rely on this: make the sources two fact kinds and let a rule
choose.

## Finding collisions

```csharp
await using var collisions = year.QueryCollisions<Title>(ct);
await foreach (var collision in collisions)
    Console.WriteLine($"{collision.Key}: {collision.Holder}, values differ: {collision.Differs}");
```

- `Key` is an accessor from which only the key can be read.
- `Holder` has the job and the fact as the job made it. The job prints as `title(ivanov.pdf)`, and
  its `Rule` is the object that you declared.
- `HeldBack` has the others, in the order in which they would take over.
- `Differs` says whether the jobs made different values, and `HasManualEntry` whether a manual entry
  counts instead.

## What is saved

Each version stores when it joined, as the number of the save it was part of:

| Version | Fact | Title | Made by | Current | Joined |
| --- | --- | --- | --- | --- | --- |
| 70 | 70 | Sorting lists | `title`, `ivanov.pdf` | yes | 3 |
| 85 | 70 | Sorting | `title`, `ivanov_v2.pdf` | yes | 6 |

A new version copies the number from the one it replaces, by the same job or the previous manual
entry, if that was current and had content. Otherwise it gets the number of its own save.

The holder is found on read:

- A candidate's **place** is the larger of its own number and the place of its job's anchor fact.
  This is why removing and returning `ivanov.pdf` at save 8 moves its title from 3 to 8, without
  writing to the title.
- The place of an input fact, and of a candidate of a rule without an anchor, is its own number.
- A fact's place is the smallest among its live candidates and manual entry. Correcting a fact by
  hand therefore does not cost the jobs below it their place.
- The smallest place wins. Ties go to the order of the rules, then to the job's key.

In one rare case a job loses its place without stopping: when its anchor fact is itself in a
collision and passes to a holder with a later place. Withdrawing a manual retraction gives the
jobs below it their old places back.

Next: [Computed properties](15-computed-properties.md)
