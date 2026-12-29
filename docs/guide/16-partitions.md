# 16. Partitions

A partition is a separate set of facts and jobs, such as the theses of one year:

```csharp
record struct Year(int Value);
PartitionKey<Year> years = facts.PartitionKey<Year>();

await using var current = await engine.OpenPartition(years, new Year(2026), new PartitionOptions
{
    Mode = PartitionMode.OpenOrCreate,
    InputFolders = { [rules.Theses] = scans2026 },
}, ct);
await using var last = await engine.OpenPartition(years, new Year(2025), new PartitionOptions
{
    Mode = PartitionMode.Open,
    InputFolders = { [rules.Theses] = scans2025 },
}, ct);
```

The same key in two partitions names two different facts. Nothing in one partition depends on
another, so a rescan of 2026 never touches 2025.

- The engine saves the partition's key but does not interpret it.
- By default, opening a partition that does not exist is an error, so a typo does not create one.
- Each partition has its own input folders, [output folders](10-publishing.md) and at most one open
  run. Two partitions can be run at the same time.
- Fact kinds and rules are shared by all partitions.

Every call works on one partition, except a migration, `FullCheck` and `DeleteUnusedFiles`, which
cover the whole database.

A partition is not the same as a [closure](13-running-part-of-the-work.md): a closure only narrows
what a query returns, while a partition decides what a job can see.

## What is saved

One row for each partition. Every fact, run and attempt belongs to one.

Next: [Changing the declarations](17-changing-declarations.md)
