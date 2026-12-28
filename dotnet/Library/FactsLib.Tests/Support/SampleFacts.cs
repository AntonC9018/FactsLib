namespace FactsLib.Tests;

[FactKind]
public sealed record Pdf([FactKey] string Path, FactFile File);

[FactKind]
public sealed record Page([FactKey] PageKey Key, FactFile Image);

public readonly record struct PageKey(string Pdf, int Number);

public enum DocType
{
    Title = 1,
    Other = 2,
}

public readonly record struct Year(int Value);

[FactKind]
public sealed record BulkItem([FactKey] int Id, string Text, byte[] Payload);

[FactKind]
public sealed record MultiKeyRuntimeFact([FactKey] string Group, [FactKey] int Number, string Value);

[FactKind]
public sealed record ComputedCollisionFact([FactKey] int Id, int? OptId, string Text)
{
    public int Scanner => 42;
}
