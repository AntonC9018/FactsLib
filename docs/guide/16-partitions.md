# 16. Partitions

A partition is a separate set of facts and jobs, such as the theses of one year:

```csharp
record struct Year(int Value);
facts.PartitionKey<Year>();

using var current = engine.OpenPartition(new Year(2026), PartitionMode.OpenOrCreate,
    folders => folders["theses"] = scans2026);
using var last = engine.OpenPartition(new Year(2025), PartitionMode.Open,
    folders => folders["theses"] = scans2025);
```

The same key in two partitions names two different facts. Nothing in one partition depends on
another, so a rescan of 2026 never touches 2025.

- The engine saves the partition's key but does not interpret it.
- By default, opening a partition that does not exist is an error, so a typo does not create one.
- Each partition has its own input folders and at most one open run. Two partitions can be run at
  the same time.
- Fact kinds and rules are shared by all partitions.

Every call works on one partition, except `Migrate`, `FullCheck` and `DeleteUnusedFiles`, which
cover the whole database.

A partition is not the same as a [closure](13-running-part-of-the-work.md): a closure only narrows
what a query returns, while a partition decides what a job can see.

## What is saved

One row for each partition. Every fact, run and attempt belongs to one.

Next: [Changing the declarations](17-changing-declarations.md)
