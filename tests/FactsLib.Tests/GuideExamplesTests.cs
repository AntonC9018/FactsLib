using System.Reflection;
using System.Text;
using Microsoft.Data.Sqlite;

namespace FactsLib.Tests.Guide;

[FactKind]
public sealed record Pdf([FactKey] string Path, FileContent File);

[FactKind]
public sealed record Page([FactKey] PageKey Key, FileContent Image);

[FactKind]
public sealed record Classification([FactKey] PageKey Page, DocType Type, string? Name, int? Count);

public readonly record struct PageKey(string Pdf, int Number);

public readonly record struct MatchedPage(string Pdf, int Number, string? Scanner, int Dpi, string ImagePath);

public enum DocType
{
    Title = 1,
    Other = 2,
}

public readonly record struct Year(int Value);

[FactKind]
public sealed record AllTypesFact(
    [FactKey] string Key,
    int IntValue,
    long LongValue,
    bool BoolValue,
    DocType EnumValue,
    DateTimeOffset Timestamp,
    DateOnly Date,
    Guid Id,
    string ShortText,
    string LongText,
    byte[] ShortBytes,
    byte[] LongBytes,
    FileContent File,
    Hash<string> TextHash,
    Hash<byte[]> BytesHash,
    Fingerprint<string> TextPrint,
    Fingerprint<byte[]> BytesPrint,
    string? OptionalText,
    int? OptionalInt);

[FactKind]
public sealed record BulkItem([FactKey] int Id, string Text, byte[] Payload);

public sealed record UndeclaredFact([FactKey] string Id);

public sealed record ChangedPdf([FactKey] string Path, int Size);

public enum BigFlags : ulong
{
    None = 0,
    HighBit = 1UL << 63,
    All = ulong.MaxValue,
}

public sealed record UlongEnumFact(string Key, BigFlags Flags);

public sealed record OptionalFilterFact(
    string Key,
    DateOnly? OptDate,
    DateTimeOffset? OptTimestamp,
    Guid? OptToken,
    Hash<string>? OptTextHash,
    Fingerprint<string>? OptTextFp);

public abstract class HiddenBaseFact
{
    public string Key { get; set; } = string.Empty;
    public int Value { get; set; }
}

public sealed class HiddenDerivedFact : HiddenBaseFact
{
    public new string Value { get; set; } = string.Empty;
    internal int InternalScore { get; set; }
}

public sealed record CaseDistinctFact(string Id, string id);

public abstract class NonRecordWithCopyCtorBase
{
    protected internal int ProtectedInternalIgnored { get; set; }
}

public sealed class NonRecordWithCopyCtor : NonRecordWithCopyCtorBase
{
    public NonRecordWithCopyCtor(string id, int value)
    {
        Id = id;
        Value = value;
    }

    public NonRecordWithCopyCtor(NonRecordWithCopyCtor other)
    {
        Id = other.Id;
        Value = other.Value;
    }

    public string Id { get; }
    public int Value { get; }
}

public sealed class DuplicateCaseParamFact
{
    public DuplicateCaseParamFact(int count, int Count)
    {
        Count = count + Count;
    }

    public int Count { get; }
}

public sealed record NestedLayoutOuter(PageKey Key, string Label);

public sealed class GuideExamplesTests
{
    [Fact]
    public async Task Chapter2_GeneratedKinds_RecordRescanRetractHistoryAndQueries()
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
        FactKind<Page> pages = facts.Kind<Page>();
        OptionalPropertyId<Page, string> scanner = pages.AddOptionalProperty<string>("Scanner");
        PropertyId<Page, int> dpi = pages.AddProperty<int>("Dpi");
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
        await foreach (Accessor<Page> p in year.QueryCurrent<Page>(
            p => p.Key.Pdf == "ion.pdf" && Facts.GetValue(p, scanner) == "Canon" && Facts.GetValue(p, dpi) > 200,
            ct))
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
        await foreach (Accessor<Pdf> p in year.QueryCurrent<Pdf>(p => p.File.Hash == ionFile.Hash, ct))
        {
            matchedPdfs.Add(p.Path.GetValue());
        }
        Assert.Equal(["ion.pdf"], matchedPdfs);

        // QueryAllCurrent on Classification + nullable checks.
        var matchedClassifications = new List<PageKey>();
        await foreach (Accessor<Classification> c in year.QueryAllCurrent<Classification>(ct))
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
        await foreach (Accessor<Page> p in year.QueryCurrent(canonOrMissing & dpi.EqualTo(300), ct))
        {
            filtered300.Add(p.Key.Number);
        }
        Assert.Equal([1], filtered300);

        var missingScanner = new List<int>();
        await foreach (Accessor<Page> p in year.QueryCurrent(scanner.IsMissing(), ct))
        {
            missingScanner.Add(p.Key.Number);
        }
        Assert.Equal([2], missingScanner);

        Assert.True(File.Exists(adaPath));
        Assert.True(File.Exists(oldPath));
    }

    [Fact]
    public async Task Chapter2_AllPropertyTypes_RoundTripCorrectly()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string inputDir = temp.CreateSubfolder("files");
        temp.WriteFile(inputDir, "sample.bin", "payload-for-all-types"u8);
        string dbPath = temp.PathOf("all-types.db");

        var facts = new FactsBuilder();
        InputFolder folder = facts.InputFolder("files");
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<AllTypesFact>();

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);

        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        options.InputFolders[folder] = inputDir;
        await using Partition part = await engine.OpenPartition(years, new Year(2026), options, ct);
        FileContent file = await part.InputFile(folder, "sample.bin", ct);

        string longText = new('L', 64);
        byte[] shortBytes = [1, 2, 3];
        byte[] longBytes = Enumerable.Range(0, 80)
            .Select(static i => (byte) i)
            .ToArray();
        var timestamp = new DateTimeOffset(2026, 12, 20, 14, 30, 0, TimeSpan.Zero);
        var date = new DateOnly(2026, 12, 20);
        var id = Guid.NewGuid();
        Hash<string> textHash = Hash.Of(longText);
        Hash<byte[]> bytesHash = Hash.Of(longBytes);
        Fingerprint<string> textPrint = Fingerprint.Of(longText);
        Fingerprint<byte[]> bytesPrint = Fingerprint.Of(shortBytes);

        var withEmptyString = new AllTypesFact(
            Key: "empty",
            IntValue: 42,
            LongValue: 9_876_543_210L,
            BoolValue: true,
            EnumValue: DocType.Title,
            Timestamp: timestamp,
            Date: date,
            Id: id,
            ShortText: "hi",
            LongText: longText,
            ShortBytes: shortBytes,
            LongBytes: longBytes,
            File: file,
            TextHash: textHash,
            BytesHash: bytesHash,
            TextPrint: textPrint,
            BytesPrint: bytesPrint,
            OptionalText: string.Empty,
            OptionalInt: 7);

        var withMissingOptionals = withEmptyString with
        {
            Key = "missing",
            BoolValue = false,
            EnumValue = DocType.Other,
            OptionalText = null,
            OptionalInt = null,
        };

        using (ChangeSet changes = part.NewChangeSet())
        {
            changes.RecordRange([withEmptyString, withMissingOptionals]);
            ChangeCounts counts = await changes.Save(ct);
            Assert.Equal(2, counts.Added);
        }

        var results = new Dictionary<string, AllTypesFact>(StringComparer.Ordinal);
        await foreach (Accessor<AllTypesFact> row in part.QueryAllCurrent<AllTypesFact>(ct))
        {
            AllTypesFact copy = row.GetValue();
            results[copy.Key] = copy;
        }

        Assert.Equal(2, results.Count);

        AllTypesFact a = results["empty"];
        Assert.Equal(42, a.IntValue);
        Assert.Equal(9_876_543_210L, a.LongValue);
        Assert.True(a.BoolValue);
        Assert.Equal(DocType.Title, a.EnumValue);
        Assert.Equal(timestamp, a.Timestamp);
        Assert.Equal(date, a.Date);
        Assert.Equal(id, a.Id);
        Assert.Equal("hi", a.ShortText);
        Assert.Equal(longText, a.LongText);
        Assert.Equal(shortBytes, a.ShortBytes);
        Assert.Equal(longBytes, a.LongBytes);
        Assert.Equal(file, a.File);
        Assert.Equal(textHash, a.TextHash);
        Assert.Equal(bytesHash, a.BytesHash);
        Assert.Equal(textPrint, a.TextPrint);
        Assert.Equal(bytesPrint, a.BytesPrint);
        Assert.NotNull(a.OptionalText);
        Assert.Equal(string.Empty, a.OptionalText);
        Assert.Equal(7, a.OptionalInt);

        AllTypesFact b = results["missing"];
        Assert.False(b.BoolValue);
        Assert.Equal(DocType.Other, b.EnumValue);
        Assert.Null(b.OptionalText);
        Assert.Null(b.OptionalInt);
    }

    [Fact]
    public async Task Chapter16_Partitions_ModesIsolationAndInputFolders()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string dir2025 = temp.CreateSubfolder("y2025");
        string dir2026 = temp.CreateSubfolder("y2026");
        temp.WriteFile(dir2025, "doc.pdf", "from-2025"u8);
        temp.WriteFile(dir2026, "doc.pdf", "from-2026"u8);
        string dbPath = temp.PathOf("partitions.db");

        var facts = new FactsBuilder();
        InputFolder docs = facts.InputFolder("docs");
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<Pdf>();

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);

        var openOnly = new PartitionOptions
        {
            Mode = PartitionMode.Open,
        };
        await Assert.ThrowsAsync<PartitionNotFoundException>(() =>
            engine.OpenPartition(years, new Year(2026), openOnly, ct));

        var create2026 = new PartitionOptions
        {
            Mode = PartitionMode.Create,
        };
        create2026.InputFolders[docs] = dir2026;
        await using (Partition p2026 = await engine.OpenPartition(years, new Year(2026), create2026, ct))
        {
            FileContent f = await p2026.InputFile(docs, "doc.pdf", ct);
            Hash<byte[]> expected2026 = Hash.Of("from-2026"u8);
            Assert.Equal(expected2026, f.Hash);
            using ChangeSet cs = p2026.NewChangeSet();
            cs.Record(new Pdf("doc.pdf", f));
            await cs.Save(ct);
        }

        var duplicateCreate = new PartitionOptions
        {
            Mode = PartitionMode.Create,
        };
        await Assert.ThrowsAsync<PartitionExistsException>(() =>
            engine.OpenPartition(years, new Year(2026), duplicateCreate, ct));

        var openOrCreate2025 = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        openOrCreate2025.InputFolders[docs] = dir2025;
        await using (Partition p2025 = await engine.OpenPartition(years, new Year(2025), openOrCreate2025, ct))
        {
            FileContent f = await p2025.InputFile(docs, "doc.pdf", ct);
            Assert.Equal(Hash.Of("from-2025"u8), f.Hash);
            using ChangeSet cs = p2025.NewChangeSet();
            cs.Record(new Pdf("doc.pdf", f));
            await cs.Save(ct);
        }

        await using (Partition p2026 = await engine.OpenPartition(years, new Year(2026), openOnly, ct))
        {
            var items = new List<Pdf>();
            await foreach (Accessor<Pdf> row in p2026.QueryAllCurrent<Pdf>(ct))
            {
                items.Add(row.GetValue());
            }
            Hash<byte[]> actual2026 = Assert.Single(items).File.Hash;
            Assert.Equal(Hash.Of("from-2026"u8), actual2026);
        }

        await using (Partition p2025 = await engine.OpenPartition(years, new Year(2025), openOnly, ct))
        {
            var items = new List<Pdf>();
            await foreach (Accessor<Pdf> row in p2025.QueryAllCurrent<Pdf>(ct))
            {
                items.Add(row.GetValue());
            }
            Hash<byte[]> actual2025 = Assert.Single(items).File.Hash;
            Assert.Equal(Hash.Of("from-2025"u8), actual2025);
        }
    }

    [Fact]
    public async Task Chapter20_AddKindByHand_MatchesGeneratedSchemaAndRejectsMissingMembers()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string scanDir = temp.CreateSubfolder("scans");
        temp.WriteFile(scanDir, "ion.pdf", "pdf-bytes"u8);
        string dbPath = temp.PathOf("byhand.db");

        // Create database with generated [FactKind] shape.
        var generated = new FactsBuilder();
        InputFolder genFolder = generated.InputFolder("theses");
        PartitionKey<Year> genYears = generated.PartitionKey<Year>();
        generated.Kind<Page>();

        await using (FactsEngine genEngine = await generated.Open($"Data Source={dbPath}", ct))
        {
            await genEngine.Migrate(ct);
            var opts = new PartitionOptions
            {
                Mode = PartitionMode.OpenOrCreate,
            };
            opts.InputFolders[genFolder] = scanDir;
            await using Partition part = await genEngine.OpenPartition(genYears, new Year(2026), opts, ct);
            FileContent f = await part.InputFile(genFolder, "ion.pdf", ct);
            using ChangeSet cs = part.NewChangeSet();
            var page = new Page(new PageKey("ion.pdf", 1), f);
            cs.Record(page);
            await cs.Save(ct);
        }

        // Reopen the exact same database declaring Page by hand via AddKind<Page>.
        var manual = new FactsBuilder();
        InputFolder manFolder = manual.InputFolder("theses");
        PartitionKey<Year> manYears = manual.PartitionKey<Year>();
        FactKind<Page> pages = manual.AddKind<Page>("Page");
        PropertyId<Page, string> keyPdf = pages.AddProperty<string>("Key.Pdf", PropertyFlags.Key);
        PropertyId<Page, int> keyNumber = pages.AddProperty<int>("Key.Number", PropertyFlags.Key);
        PropertyId<Page, FileContent> image = pages.AddProperty<FileContent>("Image");
        Assert.Equal("Key.Pdf", keyPdf.Name);
        Assert.Equal("Key.Number", keyNumber.Name);
        Assert.Equal("Image", image.Name);

        await using (FactsEngine manEngine = await manual.Open($"Data Source={dbPath}", ct))
        {
            Assert.False(manEngine.NeedsMigration);
            var opts = new PartitionOptions
            {
                Mode = PartitionMode.Open,
            };
            opts.InputFolders[manFolder] = scanDir;
            await using Partition part = await manEngine.OpenPartition(manYears, new Year(2026), opts, ct);
            var loaded = new List<Page>();
            await foreach (Accessor<Page> row in part.QueryAllCurrent<Page>(ct))
            {
                loaded.Add(row.GetValue());
            }
            Page page = Assert.Single(loaded);
            Assert.Equal(new PageKey("ion.pdf", 1), page.Key);
            Assert.Equal("ion.pdf", page.Image.Path);
        }

        // Missing member on AddKind<TFact> throws at Open.
        var incomplete = new FactsBuilder();
        FactKind<Page> broken = incomplete.AddKind<Page>("Page");
        broken.AddProperty<string>("Key.Pdf", PropertyFlags.Key);
        broken.AddProperty<int>("Key.Number", PropertyFlags.Key);
        // Intentionally omit Image.
        string incompleteDb = temp.PathOf("incomplete.db");
        await Assert.ThrowsAsync<InvalidOperationException>(() =>
            incomplete.Open($"Data Source={incompleteDb}", ct));
    }

    [Fact]
    public async Task Chapter20_ExtraProperties_AndMissingRequiredExtraProperty()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string scanDir = temp.CreateSubfolder("scans");
        temp.WriteFile(scanDir, "ion.pdf", "pdf-bytes"u8);
        string dbPath = temp.PathOf("extras.db");

        var facts = new FactsBuilder();
        InputFolder folder = facts.InputFolder("theses");
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        FactKind<Page> pages = facts.Kind<Page>();
        OptionalPropertyId<Page, string> scanner = pages.AddOptionalProperty<string>("Scanner");
        PropertyId<Page, int> dpi = pages.AddProperty<int>("Dpi");

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);

        var opts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        opts.InputFolders[folder] = scanDir;
        await using Partition part = await engine.OpenPartition(years, new Year(2026), opts, ct);
        FileContent file = await part.InputFile(folder, "ion.pdf", ct);
        var model = new Page(new PageKey("ion.pdf", 1), file);

        // Recording without required extra property Dpi fails.
        using (ChangeSet bad = part.NewChangeSet())
        {
            Assert.ThrowsAny<Exception>(() => bad.Record(pages.NewFact(model)));
        }

        using (ChangeSet cs = part.NewChangeSet())
        {
            Fact<Page> enriched = pages.NewFact(model)
                .Set(scanner, "Canon")
                .Set(dpi, 300);
            cs.Record(enriched);
            await cs.Save(ct);
        }

        await foreach (Accessor<Page> p in part.QueryCurrent<Page>(x => Facts.GetValue(x, scanner) == "Canon", ct))
        {
            Assert.Equal("Canon", p.GetAccessor(scanner)?.GetValue());
            Assert.Equal(300, p.GetValue(dpi));
            // GetValue() returns only the Page record itself (extra properties excluded).
            Assert.Equal(model, p.GetValue());
        }
    }

    [Fact]
    public async Task Chapter20_UntypedKindAndPartitionKey_AndRuntimeUndeclaredTypeCheck()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string scanDir = temp.CreateSubfolder("scans");
        temp.WriteFile(scanDir, "ion.pdf", "pdf-bytes"u8);
        string dbPath = temp.PathOf("untyped.db");

        var facts = new FactsBuilder();
        InputFolder folder = facts.InputFolder("theses");
        PartitionKey batches = facts.AddPartitionKey();
        PropertyId<int> batchYear = batches.AddProperty<int>("Year");
        PropertyId<string> faculty = batches.AddProperty<string>("Faculty");

        FactKind page = facts.AddKind("Page");
        PropertyId<string> pdf = page.AddProperty<string>("Pdf", PropertyFlags.Key);
        PropertyId<int> number = page.AddProperty<int>("Number", PropertyFlags.Key);
        PropertyId<FileContent> image = page.AddProperty<FileContent>("Image");
        OptionalPropertyId<string> note = page.AddOptionalProperty<string>("Note");

        FactKind other = facts.AddKind("Other");
        PropertyId<string> otherKey = other.AddProperty<string>("Id", PropertyFlags.Key);

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);

        PartitionKeyBuilder keyBuilder = batches.NewKey()
            .Set(batchYear, 2026)
            .Set(faculty, "CS");
        var opts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        opts.InputFolders[folder] = scanDir;
        await using Partition part = await engine.OpenPartition(keyBuilder, opts, ct);
        FileContent file = await part.InputFile(folder, "ion.pdf", ct);

        // Wrong-kind property throws.
        Assert.Throws<ArgumentException>(() => page.NewFact().Set(otherKey, "wrong"));
        // Non-key property on NewKey throws.
        Assert.Throws<ArgumentException>(() => page.NewKey().Set(image, file));

        // Undeclared CLR type throws ArgumentException at runtime when bypassed through a generic helper.
        using (ChangeSet bad = part.NewChangeSet())
        {
            Assert.Throws<ArgumentException>(() => RecordAny(bad, new UndeclaredFact("x")));
        }

        Fact fact1 = page.NewFact()
            .Set(pdf, "ion.pdf")
            .Set(number, 1)
            .Set(image, file)
            .Set(note, "first");
        Fact fact2 = page.NewFact()
            .Set(pdf, "ion.pdf")
            .Set(number, 2)
            .Set(image, file)
            .Set(note, null);

        using (ChangeSet cs = part.NewChangeSet())
        {
            cs.Rescan(page, [fact1, fact2]);
            ChangeCounts counts = await cs.Save(ct);
            Assert.Equal(2, counts.Added);
        }

        Filter filter = pdf.EqualTo("ion.pdf") & note.IsMissing();
        var numbers = new List<int>();
        await foreach (Accessor row in part.QueryCurrent(page, filter, ct))
        {
            numbers.Add(row.GetValue(number));
            Assert.Equal("ion.pdf", row.GetAccessor(pdf).GetValue());
            Assert.Null(row.GetValue(note));
        }
        Assert.Equal([2], numbers);

        // Retract via untyped FactKeyBuilder -> FactKey.
        using (ChangeSet cs = part.NewChangeSet())
        {
            FactKeyBuilder kb = page.NewKey()
                .Set(pdf, "ion.pdf")
                .Set(number, 2);
            FactKey fk = kb;
            cs.Retract(fk);
            ChangeCounts counts = await cs.Save(ct);
            Assert.Equal(1, counts.Retracted);
        }

        int remaining = await CountCurrentAsync(part, page, ct);
        Assert.Equal(1, remaining);
    }

    [Fact]
    public async Task Chapter21_AccessorMemory_FormattingDictionaryAndLifetime()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string dbPath = temp.PathOf("memory.db");

        var facts = new FactsBuilder();
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<BulkItem>();

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);

        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using Partition part = await engine.OpenPartition(years, new Year(2026), openOpts, ct);

        // Insert 301 rows so QueryAllCurrent spans more than one 256-row page,
        // including two distinct rows with equal text ("item-0").
        const int uniqueRows = 300;
        const int rowCount = uniqueRows + 1;
        var items = new List<BulkItem>(rowCount);
        for (int i = 0; i < uniqueRows; i++)
        {
            items.Add(new BulkItem(Id: i, Text: $"item-{i}", Payload: [(byte) (i & 0xFF), 1, 2]));
        }
        items.Add(new BulkItem(Id: uniqueRows, Text: "item-0", Payload: [9, 9, 9]));

        using (ChangeSet cs = part.NewChangeSet())
        {
            cs.RecordRange(items);
            await cs.Save(ct);
        }

        Accessor<BulkItem> savedFromFirstPage = default;
        Accessor<string> savedTextFromFirstPage = default;
        Accessor<byte[]> savedPayloadFromFirstPage = default;
        Accessor<string> firstItemZeroText = default;
        Accessor<string> secondItemZeroText = default;
        var dict = new Dictionary<Accessor<string>, int>();
        var copiedTexts = new List<string>(rowCount);
        bool checkedFormatting = false;
        bool firstPageReadableOnSecondPage = false;

        int seen = 0;
        await foreach (Accessor<BulkItem> row in part.QueryAllCurrent<BulkItem>(ct))
        {
            if (seen == 0)
            {
                savedFromFirstPage = row;
                savedTextFromFirstPage = row.Text;
                savedPayloadFromFirstPage = row.Payload;
                dict[row.Text] = row.Id;

                byte[] expectedUtf8 = Encoding.UTF8.GetBytes($"item-{row.Id}");
                Assert.Equal(expectedUtf8, row.Text.Utf8.ToArray());
                Assert.Equal([(byte) (row.Id & 0xFF), 1, 2], row.Payload.Span.ToArray());

                if (!checkedFormatting)
                {
                    checkedFormatting = true;
                    AssertTextFormatting(row.Text, $"item-{row.Id}");
                }
            }
            else if (seen == 256)
            {
                // Kept query accessors remain readable across page boundaries even after forced GC.
                ForceGc();
                int keptId = savedFromFirstPage.Id;
                byte[] expectedKeptUtf8 = Encoding.UTF8.GetBytes($"item-{keptId}");
                byte[] expectedKeptPayload = [(byte) (keptId & 0xFF), 1, 2];
                Assert.Equal(expectedKeptUtf8, savedTextFromFirstPage.Utf8.ToArray());
                Assert.Equal($"item-{keptId}", savedTextFromFirstPage.GetValue());
                Assert.Equal(expectedKeptPayload, savedPayloadFromFirstPage.Span.ToArray());
                Assert.Equal(expectedKeptPayload, savedPayloadFromFirstPage.GetValue());
                firstPageReadableOnSecondPage = true;
            }

            if (row.Id == 0)
            {
                firstItemZeroText = row.Text;
            }
            else if (row.Id == uniqueRows)
            {
                secondItemZeroText = row.Text;
            }

            copiedTexts.Add(row.Text.GetValue());
            seen++;
        }

        Assert.Equal(rowCount, seen);
        Assert.True(firstPageReadableOnSecondPage);
        Assert.Equal(rowCount, copiedTexts.Count);
        Assert.Contains("item-0", copiedTexts);
        Assert.Contains("item-299", copiedTexts);
        Assert.Single(dict);

        // Two distinct rows with equal text agree on Equals and GetHashCode.
        Assert.Equal(firstItemZeroText, secondItemZeroText);
        Assert.Equal(firstItemZeroText.GetHashCode(), secondItemZeroText.GetHashCode());
        var textDict = new Dictionary<Accessor<string>, int>
        {
            [firstItemZeroText] = 1,
        };
        Assert.True(textDict.ContainsKey(secondItemZeroText));
        textDict[secondItemZeroText] = 2;
        Assert.Single(textDict);
        Assert.Equal(2, textDict[firstItemZeroText]);

        // Kept accessors remain readable after the query loop finishes and GC runs.
        ForceGc();
        int savedIdAfterLoop = savedFromFirstPage.Id;
        string savedTextAfterLoop = savedTextFromFirstPage.GetValue();
        byte[] savedPayloadAfterLoop = [(byte) (savedIdAfterLoop & 0xFF), 1, 2];
        Assert.Equal($"item-{savedIdAfterLoop}", savedTextAfterLoop);
        Assert.Equal(Encoding.UTF8.GetBytes(savedTextAfterLoop), savedTextFromFirstPage.Utf8.ToArray());
        Assert.Equal(savedPayloadAfterLoop, savedPayloadFromFirstPage.Span.ToArray());
        Assert.Equal(savedPayloadAfterLoop, savedPayloadFromFirstPage.GetValue());

        // Kept accessors remain readable even after closing the partition, closing the engine, and forcing GC.
        await part.DisposeAsync();
        await engine.DisposeAsync();
        ForceGc();
        Assert.Equal(savedIdAfterLoop, savedFromFirstPage.GetValue().Id);
        Assert.Equal(savedTextAfterLoop, savedTextFromFirstPage.GetValue());
        Assert.Equal(Encoding.UTF8.GetBytes(savedTextAfterLoop), savedTextFromFirstPage.Utf8.ToArray());
        Assert.Equal(savedPayloadAfterLoop, savedPayloadFromFirstPage.Span.ToArray());
        Assert.Equal(savedPayloadAfterLoop, savedPayloadFromFirstPage.GetValue());
    }

    [Fact]
    public async Task ForeignInputFolder_RejectedByOpenPartitionAndInputFile()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string scanDir = temp.CreateSubfolder("scans");
        temp.WriteFile(scanDir, "doc.pdf", "pdf-bytes"u8);
        string dbPath = temp.PathOf("folder-ownership.db");

        var otherBuilder = new FactsBuilder();
        InputFolder foreignDocs = otherBuilder.InputFolder("docs");

        var facts = new FactsBuilder();
        InputFolder ownDocs = facts.InputFolder("docs");
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<Pdf>();

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);

        var foreignOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        foreignOpts.InputFolders[foreignDocs] = scanDir;
        await Assert.ThrowsAsync<ArgumentException>(() =>
            engine.OpenPartition(years, new Year(2026), foreignOpts, ct));

        var ownOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        ownOpts.InputFolders[ownDocs] = scanDir;
        await using Partition part = await engine.OpenPartition(years, new Year(2026), ownOpts, ct);

        await Assert.ThrowsAsync<ArgumentException>(() =>
            part.InputFile(foreignDocs, "doc.pdf", ct));

        FileContent valid = await part.InputFile(ownDocs, "doc.pdf", ct);
        Assert.Equal(ownDocs, valid.Folder);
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
            Assert.Equal(new ChangeCounts(Added: 3, Changed: 0, Retracted: 0, Unchanged: 0), counts);
        }

        var ids = new List<int>();
        await foreach (Accessor<BulkItem> row in part.QueryAllCurrent<BulkItem>(ct))
        {
            ids.Add(row.Id);
        }
        ids.Sort();
        Assert.Equal([1, 4, 6], ids);
    }

    [Fact]
    public void TypeMemberLayout_MatchesFactTypeAnalyzerParity()
    {
        var nonRecordMembers = TypeMemberLayout.Collect(typeof(NonRecordWithCopyCtor));
        Assert.False(nonRecordMembers.ContainsKey(nameof(NonRecordWithCopyCtor.ProtectedInternalIgnored)));
        ConstructorInfo? selectedCtor = TypeMemberLayout.SelectConstructor(
            typeof(NonRecordWithCopyCtor),
            nonRecordMembers,
            out ConstructorMemberBinding[] bindings);
        Assert.NotNull(selectedCtor);
        Assert.Equal(expected: 2, actual: bindings.Length);
        Assert.Equal(expected: 2, actual: CompositeLayout.GetLeafCount(typeof(NonRecordWithCopyCtor)));

        Assert.Equal(expected: 1, actual: CompositeLayout.GetLeafCount(typeof(DuplicateCaseParamFact)));
        Assert.Equal(expected: 3, actual: CompositeLayout.GetLeafCount(typeof(NestedLayoutOuter)));
    }

    [Fact]
    public async Task HashingAndFingerprinting_AllOverloadsAndBoundarySizes()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;

        int[] sizes = [0, 31, 32, 70_000];
        foreach (int size in sizes)
        {
            byte[] data = new byte[size];
            for (int i = 0; i < size; i++)
            {
                data[i] = (byte) ((i * 31) & 0xFF);
            }

            Hash<byte[]> fromArray = Hash.Of(data);
            Hash<byte[]> fromSpan = Hash.Of(data.AsSpan());
            await using var stream = new MemoryStream(data);
            Hash<byte[]> fromStream = await Hash.Of(stream, ct);
            Assert.Equal(fromArray, fromSpan);
            Assert.Equal(fromArray, fromStream);

            Fingerprint<byte[]> fpArray = Fingerprint.Of(data);
            Fingerprint<byte[]> fpSpan = Fingerprint.Of(data.AsSpan());
            await using var fpStreamInput = new MemoryStream(data);
            Fingerprint<byte[]> fpStream = await Fingerprint.Of(fpStreamInput, ct);
            Assert.Equal(fpArray, fpSpan);
            Assert.Equal(fpArray, fpStream);

            if (size < 32)
            {
                Assert.Equal(Convert.ToHexStringLower(data), fpArray.ToString());
            }
            else
            {
                Assert.Equal(fromArray.ToString(), fpArray.ToString());
            }
        }

        // String and Accessor<string> / Accessor<byte[]> overloads.
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<BulkItem>();
        string hashDb = temp.PathOf("hash.db");
        await using FactsEngine engine = await facts.Open($"Data Source={hashDb}", ct);
        await engine.Migrate(ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using Partition part = await engine.OpenPartition(years, new Year(2026), openOpts, ct);

        const string sampleText = "hello world";
        byte[] sampleBytes = [10, 20, 30];
        using (ChangeSet cs = part.NewChangeSet())
        {
            cs.Record(new BulkItem(Id: 1, Text: sampleText, Payload: sampleBytes));
            await cs.Save(ct);
        }

        Hash<string> expectedTextHash = Hash.Of(sampleText);
        Hash<byte[]> expectedBytesHash = Hash.Of(sampleBytes);
        Fingerprint<string> expectedTextPrint = Fingerprint.Of(sampleText);
        Fingerprint<byte[]> expectedBytesPrint = Fingerprint.Of(sampleBytes);

        await foreach (Accessor<BulkItem> row in part.QueryAllCurrent<BulkItem>(ct))
        {
            Assert.Equal(expectedTextHash, Hash.Of(row.Text));
            Assert.Equal(expectedBytesHash, Hash.Of(row.Payload));
            Assert.Equal(expectedTextPrint, Fingerprint.Of(row.Text));
            Assert.Equal(expectedBytesPrint, Fingerprint.Of(row.Payload));
        }

        // Cancelled token on async Stream overloads.
        using var cts = new CancellationTokenSource();
        await cts.CancelAsync();
        await using var empty = new MemoryStream([1, 2, 3]);
        await Assert.ThrowsAsync<OperationCanceledException>(() => Hash.Of(empty, cts.Token));
        await Assert.ThrowsAsync<OperationCanceledException>(() => Fingerprint.Of(empty, cts.Token));
    }

    [Fact]
    public async Task MigrationsAndErrorPaths_ThrowExpectedExceptions()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string scanDir = temp.CreateSubfolder("scans");
        temp.WriteFile(directory: scanDir, name: "exists.pdf", "content"u8);
        string dbPath = temp.PathOf("errors.db");

        // 1. New DB needs migration -> Migrate -> false -> reopen with same schema is false.
        var v1 = new FactsBuilder();
        v1.InputFolder("theses");
        v1.PartitionKey<Year>();
        v1.Kind<Pdf>();

        await using (FactsEngine e = await v1.Open($"Data Source={dbPath}", ct))
        {
            Assert.True(e.NeedsMigration);
            await e.Migrate(ct);
            Assert.False(e.NeedsMigration);
        }

        var v1Again = new FactsBuilder();
        InputFolder folderAgain = v1Again.InputFolder("theses");
        PartitionKey<Year> yearsAgain = v1Again.PartitionKey<Year>();
        v1Again.Kind<Pdf>();

        await using (FactsEngine e = await v1Again.Open($"Data Source={dbPath}", ct))
        {
            Assert.False(e.NeedsMigration);
            var opts = new PartitionOptions
            {
                Mode = PartitionMode.OpenOrCreate,
            };
            opts.InputFolders[folderAgain] = scanDir;
            await using Partition part = await e.OpenPartition(yearsAgain, new Year(2026), opts, ct);

            // Missing input file throws InputFileException with matching Path.
            InputFileException fileEx = await Assert.ThrowsAsync<InputFileException>(() =>
                part.InputFile(folderAgain, "does-not-exist.pdf", ct));
            Assert.Contains(
                expectedSubstring: "does-not-exist.pdf",
                actualString: fileEx.Path,
                comparisonType: StringComparison.Ordinal);

            // Cancelled token throws OperationCanceledException.
            using var cts = new CancellationTokenSource();
            await cts.CancelAsync();
            await Assert.ThrowsAsync<OperationCanceledException>(() =>
                part.InputFile(folderAgain, "exists.pdf", cts.Token));

            FileContent f = await part.InputFile(folderAgain, "exists.pdf", ct);
            using ChangeSet cs = part.NewChangeSet();
            cs.Record(new Pdf("exists.pdf", f));
            await cs.Save(ct);
        }

        // 2. Reopen with incompatible schema -> NeedsMigration true -> Migrate throws MigrationRefusedException.
        var v2 = new FactsBuilder();
        v2.InputFolder("theses");
        v2.PartitionKey<Year>();
        FactKind<ChangedPdf> changed = v2.AddKind<ChangedPdf>("Pdf");
        changed.AddProperty<string>("Path", PropertyFlags.Key);
        changed.AddProperty<int>("Size");

        await using (FactsEngine e = await v2.Open($"Data Source={dbPath}", ct))
        {
            Assert.True(e.NeedsMigration);
            await Assert.ThrowsAsync<MigrationRefusedException>(() => e.Migrate(ct));
        }

        // 3. Tamper with stored version integrity column -> reading throws DamagedDataException.
        using (var conn = new SqliteConnection($"Data Source={dbPath}"))
        {
            await conn.OpenAsync(ct);
            using SqliteCommand findTable = conn.CreateCommand();
            findTable.CommandText = "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE '%_versions' LIMIT 1;";
            string? versionsTable = (string?) await findTable.ExecuteScalarAsync(ct);
            Assert.NotNull(versionsTable);

            using SqliteCommand corrupt = conn.CreateCommand();
            corrupt.CommandText = $"UPDATE {versionsTable} SET integrity = zeroblob(32);";
            int updated = await corrupt.ExecuteNonQueryAsync(ct);
            Assert.True(updated > 0);
        }

        var v1Tampered = new FactsBuilder();
        InputFolder folderTampered = v1Tampered.InputFolder("theses");
        PartitionKey<Year> yearsTampered = v1Tampered.PartitionKey<Year>();
        v1Tampered.Kind<Pdf>();

        await using (FactsEngine e = await v1Tampered.Open($"Data Source={dbPath}", ct))
        {
            var opts = new PartitionOptions
            {
                Mode = PartitionMode.Open,
            };
            opts.InputFolders[folderTampered] = scanDir;
            await using Partition part = await e.OpenPartition(yearsTampered, new Year(2026), opts, ct);
            await Assert.ThrowsAsync<DamagedDataException>(async () =>
            {
                await foreach (Accessor<Pdf> _ in part.QueryAllCurrent<Pdf>(ct))
                {
                }
            });
        }
    }

    [Fact]
    public async Task LambdaFilters_OptionalNonConvertibleStructs_CompareAgainstNonNullableValues()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string dbPath = temp.PathOf("opt-filters.db");

        var facts = new FactsBuilder();
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        FactKind<OptionalFilterFact> kind = facts.AddKind<OptionalFilterFact>("OptionalFilterFact");
        kind.AddProperty<string>("Key", PropertyFlags.Key);
        kind.AddOptionalProperty<DateOnly>("OptDate");
        kind.AddOptionalProperty<DateTimeOffset>("OptTimestamp");
        kind.AddOptionalProperty<Guid>("OptToken");
        kind.AddOptionalProperty<Hash<string>>("OptTextHash");
        kind.AddOptionalProperty<Fingerprint<string>>("OptTextFp");

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);
        var opts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using Partition part = await engine.OpenPartition(years, new Year(2026), opts, ct);

        var targetDate = new DateOnly(2026, 6, 15);
        var targetTs = new DateTimeOffset(2026, 6, 15, 12, 0, 0, TimeSpan.Zero);
        var targetGuid = Guid.Parse("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
        Hash<string> targetHash = Hash.Of("hello");
        Fingerprint<string> targetFp = Fingerprint.Of("world");

        var full = new OptionalFilterFact("full", targetDate, targetTs, targetGuid, targetHash, targetFp);
        var empty = new OptionalFilterFact("empty", OptDate: null, OptTimestamp: null, OptToken: null, OptTextHash: null, OptTextFp: null);

        using (ChangeSet cs = part.NewChangeSet())
        {
            cs.RecordRange([full, empty]);
            await cs.Save(ct);
        }

        Assert.Equal(["full"], await QueryKeys(part.QueryCurrent<OptionalFilterFact>(x => x.OptDate == targetDate, ct)));
        Assert.Equal(["full"], await QueryKeys(part.QueryCurrent<OptionalFilterFact>(x => x.OptTimestamp == targetTs, ct)));
        Assert.Equal(["full"], await QueryKeys(part.QueryCurrent<OptionalFilterFact>(x => x.OptToken == targetGuid, ct)));
        Assert.Equal(["full"], await QueryKeys(part.QueryCurrent<OptionalFilterFact>(x => x.OptTextHash == targetHash, ct)));
        Assert.Equal(["full"], await QueryKeys(part.QueryCurrent<OptionalFilterFact>(x => x.OptTextFp == targetFp, ct)));
        Assert.Equal(["empty"], await QueryKeys(part.QueryCurrent<OptionalFilterFact>(x => x.OptDate == null, ct)));

        static async Task<List<string>> QueryKeys(IAsyncEnumerable<Accessor<OptionalFilterFact>> query)
        {
            var keys = new List<string>();
            await foreach (Accessor<OptionalFilterFact> row in query)
            {
                keys.Add(row.GetValue().Key);
            }
            return keys;
        }
    }

    [Fact]
    public async Task ByHandFactCodec_NewHiddenInternalAndMismatchValidation()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string dbPath = temp.PathOf("byhand-hidden.db");

        var facts = new FactsBuilder();
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        FactKind<HiddenDerivedFact> kind = facts.AddKind<HiddenDerivedFact>("HiddenDerived");
        kind.AddProperty<string>("Key", PropertyFlags.Key);
        kind.AddProperty<string>("Value");
        kind.AddProperty<int>("InternalScore");

        await using (FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct))
        {
            await engine.Migrate(ct);
            var opts = new PartitionOptions
            {
                Mode = PartitionMode.OpenOrCreate,
            };
            await using Partition part = await engine.OpenPartition(years, new Year(2026), opts, ct);

            var item = new HiddenDerivedFact
            {
                Key = "k1",
                Value = "derived-text",
                InternalScore = 99,
            };
            using (ChangeSet cs = part.NewChangeSet())
            {
                cs.Record(item);
                await cs.Save(ct);
            }

            var loaded = new List<HiddenDerivedFact>();
            await foreach (Accessor<HiddenDerivedFact> row in part.QueryAllCurrent<HiddenDerivedFact>(ct))
            {
                loaded.Add(row.GetValue());
            }
            HiddenDerivedFact single = Assert.Single(loaded);
            Assert.Equal("k1", single.Key);
            Assert.Equal("derived-text", single.Value);
            Assert.Equal(99, single.InternalScore);
        }

        // Declared type mismatch throws ArgumentException at Open.
        var badType = new FactsBuilder();
        FactKind<HiddenDerivedFact> badTypeKind = badType.AddKind<HiddenDerivedFact>("HiddenDerived");
        badTypeKind.AddProperty<string>("Key", PropertyFlags.Key);
        badTypeKind.AddProperty<int>("Value");
        badTypeKind.AddProperty<int>("InternalScore");
        string badTypeDb = temp.PathOf("bad-type.db");
        await Assert.ThrowsAsync<ArgumentException>(() =>
            badType.Open($"Data Source={badTypeDb}", ct));

        // Declared optionality mismatch throws ArgumentException at Open.
        var badOpt = new FactsBuilder();
        FactKind<HiddenDerivedFact> badOptKind = badOpt.AddKind<HiddenDerivedFact>("HiddenDerived");
        badOptKind.AddProperty<string>("Key", PropertyFlags.Key);
        badOptKind.AddOptionalProperty<string>("Value");
        badOptKind.AddProperty<int>("InternalScore");
        string badOptDb = temp.PathOf("bad-opt.db");
        await Assert.ThrowsAsync<ArgumentException>(() =>
            badOpt.Open($"Data Source={badOptDb}", ct));
    }

    [Fact]
    public async Task UlongEnumAndInvalidOpenModeAndCaseDistinctMembers_WorkCorrectly()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string dbPath = temp.PathOf("edge-cases.db");

        // Invalid Mode=ReadOnly must fail without freezing the builder.
        var builder = new FactsBuilder();
        PartitionKey<Year> years = builder.PartitionKey<Year>();
        FactKind<UlongEnumFact> enumKind = builder.AddKind<UlongEnumFact>("UlongEnumFact");
        enumKind.AddProperty<string>("Key", PropertyFlags.Key);
        enumKind.AddProperty<BigFlags>("Flags");

        await Assert.ThrowsAsync<ArgumentException>(() =>
            builder.Open($"Data Source={dbPath};Mode=ReadOnly", ct));

        // Builder is still mutable after failed Open.
        FactKind<CaseDistinctFact> caseKind = builder.AddKind<CaseDistinctFact>("CaseDistinct");
        caseKind.AddProperty<string>("Id", PropertyFlags.Key);
        caseKind.AddProperty<string>("id");
        Assert.Equal(expected: 2, actual: CompositeLayout.GetLeafCount(typeof(CaseDistinctFact)));

        await using FactsEngine engine = await builder.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);
        var opts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using Partition part = await engine.OpenPartition(years, new Year(2026), opts, ct);

        using (ChangeSet cs = part.NewChangeSet())
        {
            cs.RecordRange([
                new UlongEnumFact("none", BigFlags.None),
                new UlongEnumFact("high", BigFlags.HighBit),
                new UlongEnumFact("all", BigFlags.All),
            ]);
            cs.RecordRange([
                new CaseDistinctFact(Id: "UPPER-1", id: "lower-1"),
                new CaseDistinctFact(Id: "UPPER-2", id: "lower-2"),
            ]);
            await cs.Save(ct);
        }

        var enumRows = new Dictionary<string, BigFlags>(StringComparer.Ordinal);
        await foreach (Accessor<UlongEnumFact> row in part.QueryAllCurrent<UlongEnumFact>(ct))
        {
            UlongEnumFact value = row.GetValue();
            enumRows[value.Key] = value.Flags;
        }
        Assert.Equal(expected: BigFlags.None, actual: enumRows["none"]);
        Assert.Equal(expected: BigFlags.HighBit, actual: enumRows["high"]);
        Assert.Equal(expected: BigFlags.All, actual: enumRows["all"]);

        var caseRows = new List<CaseDistinctFact>();
        Accessor<CaseDistinctFact> firstCaseAccessor = default;
        Accessor<CaseDistinctFact> secondCaseAccessor = default;
        await foreach (Accessor<CaseDistinctFact> row in part.QueryAllCurrent<CaseDistinctFact>(ct))
        {
            CaseDistinctFact value = row.GetValue();
            caseRows.Add(value);
            if (value.Id == "UPPER-1")
            {
                firstCaseAccessor = row;
            }
            else
            {
                secondCaseAccessor = row;
            }
        }
        Assert.Equal(expected: 2, actual: caseRows.Count);
        Assert.Contains(expected: new CaseDistinctFact(Id: "UPPER-1", id: "lower-1"), collection: caseRows);
        Assert.Contains(expected: new CaseDistinctFact(Id: "UPPER-2", id: "lower-2"), collection: caseRows);
        Assert.NotEqual(expected: firstCaseAccessor, actual: secondCaseAccessor);
        Assert.Equal(expected: firstCaseAccessor, actual: firstCaseAccessor);
    }

    private static void ForceGc()
    {
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();
    }

    private static void AssertTextFormatting(Accessor<string> accessor, string expected)
    {
        string asString = accessor.ToString();
        Assert.Equal(expected: expected, actual: asString);

        Span<char> charBuf = stackalloc char[32];
        bool charOk = ((ISpanFormattable) accessor).TryFormat(charBuf, out int charsWritten, default, provider: null);
        Assert.True(charOk);
        string formattedChars = new(charBuf[..charsWritten]);
        Assert.Equal(expected: expected, actual: formattedChars);

        Span<byte> utf8Buf = stackalloc byte[32];
        bool utf8Ok = ((IUtf8SpanFormattable) accessor).TryFormat(utf8Buf, out int bytesWritten, default, provider: null);
        Assert.True(utf8Ok);
        string formattedUtf8 = Encoding.UTF8.GetString(utf8Buf[..bytesWritten]);
        Assert.Equal(expected: expected, actual: formattedUtf8);
    }

    private static void RecordAny<T>(ChangeSet changes, T value) where T : notnull
    {
        changes.Record(value);
    }

    private static async Task<int> CountCurrentAsync(Partition partition, FactKind kind, CancellationToken ct)
    {
        int count = 0;
        await foreach (Accessor _ in partition.QueryAllCurrent(kind, ct))
        {
            count++;
        }
        return count;
    }

    private sealed class TempFolder : IDisposable
    {
        public string Root { get; }

        public TempFolder()
        {
            string folderName = $"factslib-guide-{Guid.NewGuid():N}";
            Root = Path.Combine(Path.GetTempPath(), folderName);
            Directory.CreateDirectory(Root);
        }

        public string PathOf(string relativeName) => Path.Combine(Root, relativeName);

        public string CreateSubfolder(string name)
        {
            string dir = Path.Combine(Root, name);
            Directory.CreateDirectory(dir);
            return dir;
        }

        public string WriteFile(string directory, string name, ReadOnlySpan<byte> contents)
        {
            string path = Path.Combine(directory, name);
            File.WriteAllBytes(path, contents);
            return path;
        }

        public void Dispose()
        {
            try
            {
                if (Directory.Exists(Root))
                {
                    Directory.Delete(Root, recursive: true);
                }
            }
            catch (IOException)
            {
            }
        }
    }
}
