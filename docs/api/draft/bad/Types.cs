using FactsLib;

[FactKind]
sealed record Pdf([FactKey] string Path, FileContent File);

[FactKind]
sealed record Page([FactKey] PageKey Key, FileContent Image);

[FactKind]
sealed record Classification([FactKey] PageKey Page, DocType Type, string? Name, int? Count);

record struct PageKey(string Pdf, int Number);

enum DocType { Title = 1, Other = 2 }

record struct Year(int Value);
