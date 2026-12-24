namespace FactsLib.Tests;

[FactKind]
public sealed record Classification([FactKey] PageKey Page, DocType Type, string? Name, int? Count);

public readonly record struct MatchedPage(string Pdf, int Number, string? Scanner, int Dpi, string ImagePath);

public sealed class ChangeSetTests
{
    [Fact]
    public async Task GeneratedKinds_RecordRescanRetractHistoryAndQueries()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string scanDir = temp.CreateSubfolder("scans-2026");
        string ionPath = temp.WriteFile(scanDir, "ion.pdf", "ion-content"u8);
        string adaPath = temp.WriteFile(scanDir, "ada.pdf", "ada-content"u8);
        string oldPath = temp.WriteFile(scanDir, "old.pdf", "old-content"u8);
        string dbPath = temp.PathOf("chapter2.db");

        FactKey<Pdf, string> ionKey = Pdf.NewKey("ion.pdf");
        Assert.Equal("ion.pdf", ionKey.Value);

        var facts = new FactsBuilder();
        InputFolder theses = facts.InputFolder("theses");
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<Pdf>();
        FactKindBuilder<Page> pagesBuilder = facts.Kind<Page>();
        OptionalPropertyId<Page, string> scanner = pagesBuilder.AddOptionalProperty<string>("Scanner");
        PropertyId<Page, int> dpi = pagesBuilder.AddProperty<int>("Dpi");
        FactKind<Page> pages = pagesBuilder;
        facts.Kind<Classification>();

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        Assert.True(engine.NeedsMigration);
        await engine.Migrate(ct);
        Assert.False(engine.NeedsMigration);

        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        options.InputFolders[theses] = scanDir;
        await using Partition year = await engine.OpenPartition(years, new Year(2026), options, ct);

        FileContent ionFile = await year.InputFile(theses, "ion.pdf", ct);
        FileContent adaFile = await year.InputFile(theses, "ada.pdf", ct);
        FileContent oldFile = await year.InputFile(theses, "old.pdf", ct);

        Assert.Equal(theses, ionFile.Folder);
        Assert.Equal("ion.pdf", ionFile.Path);
        long expectedIonLength = new FileInfo(ionPath).Length;
        Assert.Equal(expectedIonLength, ionFile.Size);
        Assert.Equal(Hash.Of("ion-content"u8), ionFile.Hash);

        // Initial Record, RecordRange, and extra properties.
        using (ChangeSet changes = year.NewChangeSet())
        {
            changes.Record(new Pdf("ion.pdf", ionFile), note: "first scan");
            changes.RecordRange([new Pdf("ada.pdf", adaFile), new Pdf("old.pdf", oldFile)], note: "batch");

            var p1 = new Page(new PageKey("ion.pdf", 1), ionFile);
            Fact<Page> page1 = pages.NewFact(p1)
                .Set(scanner, "Canon")
                .Set(dpi, 300);
            var p2 = new Page(new PageKey("ion.pdf", 2), ionFile);
            Fact<Page> page2 = pages.NewFact(p2)
                .Set(scanner, null)
                .Set(dpi, 150);
            changes.RecordRange(new List<Fact<Page>> { page1, page2 });

            var c1 = new Classification(new PageKey("ion.pdf", 1), DocType.Title, Name: null, Count: 5);
            var c2 = new Classification(new PageKey("ion.pdf", 2), DocType.Other, Name: "Notes", Count: 1);
            changes.Record(c1);
            changes.Record(c2);

            ChangeCounts counts = await changes.Save(ct);
            Assert.Equal(new ChangeCounts(Added: 7, Changed: 0, Retracted: 0, Unchanged: 0), counts);
        }

        // Idempotence: re-recording identical values with a different note adds nothing.
        using (ChangeSet changes = year.NewChangeSet())
        {
            changes.Record(new Pdf("ion.pdf", ionFile), note: "second pass, different note");
            ChangeCounts counts = await changes.Save(ct);
            Assert.Equal(new ChangeCounts(Added: 0, Changed: 0, Retracted: 0, Unchanged: 1), counts);
        }

        // Update changes current value.
        using (ChangeSet changes = year.NewChangeSet())
        {
            changes.Record(new Pdf("ada.pdf", ionFile), note: "replaced content");
            ChangeCounts counts = await changes.Save(ct);
            Assert.Equal(new ChangeCounts(Added: 0, Changed: 1, Retracted: 0, Unchanged: 0), counts);
        }

        // Retract clears current fact.
        using (ChangeSet changes = year.NewChangeSet())
        {
            changes.Retract(Pdf.NewKey("old.pdf"), note: "removed");
            ChangeCounts counts = await changes.Save(ct);
            Assert.Equal(new ChangeCounts(Added: 0, Changed: 0, Retracted: 1, Unchanged: 0), counts);
        }

        // Rescan adds new, retracts omitted, and leaves unchanged.
        using (ChangeSet changes = year.NewChangeSet())
        {
            var newPdf = new Pdf("new.pdf", oldFile);
            var unchangedPdf = new Pdf("ion.pdf", ionFile);
            changes.Rescan([unchangedPdf, newPdf], note: "rescan");
            ChangeCounts counts = await changes.Save(ct);
            Assert.Equal(new ChangeCounts(Added: 1, Changed: 0, Retracted: 1, Unchanged: 1), counts);
        }

        // RetractRange removes multiple keys.
        using (ChangeSet changes = year.NewChangeSet())
        {
            FactKey<Pdf, string> k = Pdf.NewKey("new.pdf");
            changes.RetractRange([k], note: "cleanup");
            ChangeCounts counts = await changes.Save(ct);
            Assert.Equal(new ChangeCounts(Added: 0, Changed: 0, Retracted: 1, Unchanged: 0), counts);
        }

        // Lambda query on Page with nested key and Facts.GetValue for extra properties.
        var matchedPages = new List<MatchedPage>();
        await using var found = year.QueryCurrent<Page>(
            p => p.Key.Pdf == "ion.pdf" && Facts.GetValue(p, scanner) == "Canon" && Facts.GetValue(p, dpi) > 200,
            ct);
        await foreach (Accessor<Page> p in found)
        {
            string? matchedScanner = p.GetValue(scanner);
            int matchedDpi = p.GetValue(dpi);
            var matched = new MatchedPage(
                Pdf: p.Key.Pdf.GetValue(),
                Number: p.Key.Number,
                Scanner: matchedScanner,
                Dpi: matchedDpi,
                ImagePath: p.Image.Path.GetValue());
            matchedPages.Add(matched);
        }
        MatchedPage singlePage = Assert.Single(matchedPages);
        var expectedPage = new MatchedPage(Pdf: "ion.pdf", Number: 1, Scanner: "Canon", Dpi: 300, ImagePath: "ion.pdf");
        Assert.Equal(expectedPage, singlePage);

        // Lambda query on Pdf comparing file hash.
        var matchedPdfs = new List<string>();
        await using var pdfs = year.QueryCurrent<Pdf>(p => p.File.Hash == ionFile.Hash, ct);
        await foreach (Accessor<Pdf> p in pdfs)
        {
            matchedPdfs.Add(p.Path.GetValue());
        }
        Assert.Equal(["ion.pdf"], matchedPdfs);

        // QueryAllCurrent on Classification + nullable checks.
        var matchedClassifications = new List<PageKey>();
        await using var classifications = year.QueryAllCurrent<Classification>(ct);
        await foreach (Accessor<Classification> c in classifications)
        {
            if (c.Name == null && c.Count > 2 && c.Type == DocType.Title)
            {
                matchedClassifications.Add(c.Page.GetValue());
            }
        }
        Assert.Equal([new PageKey("ion.pdf", 1)], matchedClassifications);

        // Filter<TFact> with EqualTo, IsMissing, &, and |.
        Filter<Page> canonOrMissing = scanner.EqualTo("Canon") | scanner.IsMissing();
        var filtered300 = new List<int>();
        await using var matchingPages = year.QueryCurrent(canonOrMissing & dpi.EqualTo(300), ct);
        await foreach (Accessor<Page> p in matchingPages)
        {
            filtered300.Add(p.Key.Number);
        }
        Assert.Equal([1], filtered300);

        var missingScanner = new List<int>();
        await using var currentPages = year.QueryCurrent(scanner.IsMissing(), ct);
        await foreach (Accessor<Page> p in currentPages)
        {
            missingScanner.Add(p.Key.Number);
        }
        Assert.Equal([2], missingScanner);

        Assert.True(File.Exists(adaPath));
        Assert.True(File.Exists(oldPath));
    }

    [Fact]
    public async Task ChangeSet_ReentrantMutation_ThrowsAndLeavesStateConsistent()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string dbPath = temp.PathOf("reentrant.db");

        var facts = new FactsBuilder();
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<BulkItem>();

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);

        var opts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using Partition part = await engine.OpenPartition(years, new Year(2026), opts, ct);

        using (ChangeSet cs = part.NewChangeSet())
        {
            cs.Record(new BulkItem(Id: 1, Text: "before", Payload: [1]));

            IEnumerable<BulkItem> ReentrantThrowing()
            {
                yield return new BulkItem(Id: 2, Text: "outer", Payload: [2]);
                cs.Record(new BulkItem(Id: 3, Text: "inner", Payload: [3]));
            }

            Assert.Throws<InvalidOperationException>(() => cs.RecordRange(ReentrantThrowing()));

            // Catching the re-entrant failure inside the iterator leaves the outer batch intact.
            bool caughtInner = false;
            IEnumerable<BulkItem> ReentrantCatching()
            {
                yield return new BulkItem(Id: 4, Text: "kept-1", Payload: [4]);
                try
                {
                    cs.Record(new BulkItem(Id: 5, Text: "rejected", Payload: [5]));
                }
                catch (InvalidOperationException)
                {
                    caughtInner = true;
                }
                yield return new BulkItem(Id: 6, Text: "kept-2", Payload: [6]);
            }

            cs.RecordRange(ReentrantCatching());
            Assert.True(caughtInner);

            ChangeCounts counts = await cs.Save(ct);
            Assert.Equal(expected: new ChangeCounts(Added: 3, Changed: 0, Retracted: 0, Unchanged: 0), actual: counts);
        }

        var ids = new List<int>();
        await using var items = part.QueryAllCurrent<BulkItem>(ct);
        await foreach (Accessor<BulkItem> row in items)
        {
            ids.Add(row.Id);
        }
        ids.Sort();
        Assert.Equal(expected: [1, 4, 6], actual: ids);
    }
}
