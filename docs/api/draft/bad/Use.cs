using FactsLib;

static class Bad
{
    static void M(FactsBuilder facts, FactKind<Page> pages, PropertyId<Page, int> dpi,
        PropertyId<string> required, OptionalPropertyId<int> count, OptionalPropertyId<string> name,
        OptionalPropertyId<string> scanner, FactKind kind, PropertyId<FileContent> image, Fact p1,
        Fact<Pdf> pdfFact, Accessor a, Accessor<Pdf> pdfAccessor, FactKeyBuilder key, ChangeSet changes,
        PartitionKey batches, PartitionKey<Year> years, FactsEngine engine, PartitionOptions options,
        Partition year, FileContent file, Accessor<FileContent> fileAccessor, CancellationToken ct)
    {
        pages.AddProperty<string>("Name"); p1.Set(required, null); // Required text set to null
        p1.Set(required, 5); // Text property given a number
        int n = a.GetValue(count); // Optional int read as int
        key.Set(scanner, "x"); // Optional property in a key
        string s = a.GetValue(name); // Optional property read as required
        changes.Save(); // Save without a token
        bool b = pdfAccessor.Path == null; // Non-optional text compared to null
        Accessor x = pdfAccessor.Path; // Untyped accessor from a text accessor
        changes.Retract("old.pdf"); // Retract by a bare value
        changes.Retract(batches.NewKey()); // Partition key passed to Retract
        changes.RetractRange([Pdf.NewKey("a"), Page.NewKey(new PageKey("a", 1))]); // Mixed kinds in one RetractRange
        engine.OpenPartition(years, "2026", options, ct); // Wrong partition key type
        engine.OpenPartition(Pdf.NewKey("a"), options, ct); // Fact key passed to OpenPartition
        pdfFact.Set(dpi, 1); // Property of another kind
        year.QueryCurrent(kind, image.EqualTo(file), ct); // File compared by content
        var f = new FileContent(); // Constructing FileContent
        year.QueryCurrent(pages, dpi.IsMissing(), ct); // Required property checked for missing
        year.QueryCurrent(kind, image.EqualTo(fileAccessor), ct); // File accessor compared
        changes.Retract(new List<FactKey>()); // List passed to Retract
    }
}
