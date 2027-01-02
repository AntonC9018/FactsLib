namespace FactsLib.Tests;

public sealed record UndeclaredFact([FactKey] string Id);

public enum BigFlags : ulong
{
    None = 0,
    HighBit = 1UL << 63,
    All = ulong.MaxValue,
}

public sealed record UlongEnumFact(string Key, BigFlags Flags);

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

public sealed record MeasurementWithDouble(int Id, double Value);

public sealed record TypeMismatchFact(int Id, Guid Tag);

public abstract class BaseOverrideFact
{
    public abstract string? Label { get; }
}

public sealed class DerivedOverrideFact(int id, string label) : BaseOverrideFact
{
    public int Id { get; } = id;

    public override string Label { get; } = label;
}

public sealed class ByHandDeclarationTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task AddKindByHand_MatchesGeneratedSchemaAndRejectsMissingMembers()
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

        await using (FactsEngine genEngine = await generated.Open($"Data Source={dbPath}", TestHandlers.Migrate, ct))
        {
            var opts = new PartitionOptions
            {
                Mode = PartitionMode.OpenOrCreate,
            };
            opts.InputFolders[genFolder] = scanDir;
            await using Partition part = await genEngine.OpenPartition(genYears, new Year(2026), opts, ct);
            FactFile f = await part.InputFile(genFolder, "ion.pdf", ct);
            using ChangeSet cs = part.NewChangeSet();
            var page = new Page(new PageKey("ion.pdf", 1), f);
            cs.Record(page);
            await cs.Save(ct);
        }

        // Reopen the exact same database declaring Page by hand via AddKind<Page>.
        var manual = new FactsBuilder();
        InputFolder manFolder = manual.InputFolder("theses");
        PartitionKey<Year> manYears = manual.PartitionKey<Year>();
        FactKindBuilder<Page> pages = manual.AddKind<Page>("Page");
        PropertyId<Page, string> keyPdf = pages.AddProperty<string>("Key.Pdf", PropertyFlags.Key);
        PropertyId<Page, int> keyNumber = pages.AddProperty<int>("Key.Number", PropertyFlags.Key);
        PropertyId<Page, FactFile> image = pages.AddProperty<FactFile>("Image");
        Assert.Equal("Key.Pdf", keyPdf.Name);
        Assert.Equal("Key.Number", keyNumber.Name);
        Assert.Equal("Image", image.Name);

        await using (FactsEngine manEngine = await manual.Open($"Data Source={dbPath}", TestHandlers.Migrate, ct))
        {
            var opts = new PartitionOptions
            {
                Mode = PartitionMode.Open,
            };
            opts.InputFolders[manFolder] = scanDir;
            await using Partition part = await manEngine.OpenPartition(manYears, new Year(2026), opts, ct);
            var loaded = new List<Page>();
            await using var found = part.QueryAllCurrent<Page>(ct);
            await foreach (Accessor<Page> row in found)
            {
                loaded.Add(row.GetValue());
            }
            Page page = Assert.Single(loaded);
            Assert.Equal(new PageKey("ion.pdf", 1), page.Key);
            Assert.Equal("ion.pdf", page.Image.Path);
        }

        // Missing member on AddKind<TFact> throws at Open.
        var incomplete = new FactsBuilder();
        FactKindBuilder<Page> broken = incomplete.AddKind<Page>("Page");
        broken.AddProperty<string>("Key.Pdf", PropertyFlags.Key);
        broken.AddProperty<int>("Key.Number", PropertyFlags.Key);
        // Intentionally omit Image.
        string incompleteDb = temp.PathOf("incomplete.db");
        await Assert.ThrowsAsync<InvalidOperationException>(() =>
            incomplete.Open($"Data Source={incompleteDb}", TestHandlers.Migrate, ct));
    }

    [Fact]
    public async Task ExtraProperties_AndMissingRequiredExtraProperty()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string scanDir = temp.CreateSubfolder("scans");
        temp.WriteFile(scanDir, "ion.pdf", "pdf-bytes"u8);
        string dbPath = temp.PathOf("extras.db");

        var facts = new FactsBuilder();
        InputFolder folder = facts.InputFolder("theses");
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        FactKindBuilder<Page> pagesBuilder = facts.Kind<Page>();
        OptionalPropertyId<Page, string> scanner = pagesBuilder.AddOptionalProperty<string>("Scanner");
        PropertyId<Page, int> dpi = pagesBuilder.AddProperty<int>("Dpi");
        FactKind<Page> pages = pagesBuilder;

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", TestHandlers.Migrate, ct);

        var opts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        opts.InputFolders[folder] = scanDir;
        await using Partition part = await engine.OpenPartition(years, new Year(2026), opts, ct);
        FactFile file = await part.InputFile(folder, "ion.pdf", ct);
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

        await using var matchingPages = part.QueryCurrent(pages.Filter(x => Facts.GetValue(x, scanner) == "Canon"), ct);
        await foreach (Accessor<Page> p in matchingPages)
        {
            Assert.Equal("Canon", p.GetAccessor(scanner)?.GetValue());
            Assert.Equal(300, p.GetValue(dpi));
            // GetValue() returns only the Page record itself (extra properties excluded).
            Assert.Equal(model, p.GetValue());
        }
    }

    [Fact]
    public async Task UntypedKindAndPartitionKey_AndRuntimeUndeclaredTypeCheck()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string scanDir = temp.CreateSubfolder("scans");
        temp.WriteFile(scanDir, "ion.pdf", "pdf-bytes"u8);
        string dbPath = temp.PathOf("untyped.db");

        var facts = new FactsBuilder();
        InputFolder folder = facts.InputFolder("theses");
        PartitionKeyBuilder batchesBuilder = facts.AddPartitionKey();
        PropertyId<int> batchYear = batchesBuilder.AddProperty<int>("Year");
        PropertyId<string> faculty = batchesBuilder.AddProperty<string>("Faculty");
        PartitionKey batches = batchesBuilder;

        FactKindBuilder pageBuilder = facts.AddKind("Page");
        PropertyId<string> pdf = pageBuilder.AddProperty<string>("Pdf", PropertyFlags.Key);
        PropertyId<int> number = pageBuilder.AddProperty<int>("Number", PropertyFlags.Key);
        PropertyId<FactFile> image = pageBuilder.AddProperty<FactFile>("Image");
        OptionalPropertyId<string> note = pageBuilder.AddOptionalProperty<string>("Note");
        FactKind page = pageBuilder;

        FactKindBuilder other = facts.AddKind("Other");
        PropertyId<string> otherKey = other.AddProperty<string>("Id", PropertyFlags.Key);

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", TestHandlers.Migrate, ct);

        PartitionKeyValueBuilder keyBuilder = batches.NewKey()
            .Set(batchYear, 2026)
            .Set(faculty, "CS");
        var opts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        opts.InputFolders[folder] = scanDir;
        await using Partition part = await engine.OpenPartition(keyBuilder, opts, ct);
        FactFile file = await part.InputFile(folder, "ion.pdf", ct);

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
        await using var rows = part.QueryCurrent(page, filter, ct);
        await foreach (Accessor row in rows)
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
    public async Task ByHandFactCodec_NewHiddenInternalAndMismatchValidation()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string dbPath = temp.PathOf("byhand-hidden.db");

        var facts = new FactsBuilder();
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        FactKindBuilder<HiddenDerivedFact> kind = facts.AddKind<HiddenDerivedFact>("HiddenDerived");
        kind.AddProperty<string>("Key", PropertyFlags.Key);
        kind.AddProperty<string>("Value");
        kind.AddProperty<int>("InternalScore");

        await using (FactsEngine engine = await facts.Open($"Data Source={dbPath}", TestHandlers.Migrate, ct))
        {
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
            await using var found = part.QueryAllCurrent<HiddenDerivedFact>(ct);
            await foreach (Accessor<HiddenDerivedFact> row in found)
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
        FactKindBuilder<HiddenDerivedFact> badTypeKind = badType.AddKind<HiddenDerivedFact>("HiddenDerived");
        badTypeKind.AddProperty<string>("Key", PropertyFlags.Key);
        badTypeKind.AddProperty<int>("Value");
        badTypeKind.AddProperty<int>("InternalScore");
        string badTypeDb = temp.PathOf("bad-type.db");
        await Assert.ThrowsAsync<ArgumentException>(() =>
            badType.Open($"Data Source={badTypeDb}", TestHandlers.Migrate, ct));

        // Declared optionality mismatch throws ArgumentException at Open.
        var badOpt = new FactsBuilder();
        FactKindBuilder<HiddenDerivedFact> badOptKind = badOpt.AddKind<HiddenDerivedFact>("HiddenDerived");
        badOptKind.AddProperty<string>("Key", PropertyFlags.Key);
        badOptKind.AddOptionalProperty<string>("Value");
        badOptKind.AddProperty<int>("InternalScore");
        string badOptDb = temp.PathOf("bad-opt.db");
        await Assert.ThrowsAsync<ArgumentException>(() =>
            badOpt.Open($"Data Source={badOptDb}", TestHandlers.Migrate, ct));
    }

    [Fact]
    public async Task ByHandCodec_RejectsUnsupportedValueTypesAndClrMismatches()
    {
        using var temp = new TempFolder();

        // Unsupported double member must fail on Open instead of being silently dropped.
        var badDouble = new FactsBuilder();
        var mk = badDouble.AddKind<MeasurementWithDouble>("Measurement");
        mk.AddProperty<int>("Id", PropertyFlags.Key);
        var doublePath = temp.PathOf("double.db");
        var doubleDb = $"Data Source={doublePath}";
        await Assert.ThrowsAsync<ArgumentException>(() => badDouble.Open(doubleDb, TestHandlers.Migrate, Ct));

        // byte[] declared for a Guid CLR member shares (Bytes, Value) storage but must fail on Open.
        var badGuid = new FactsBuilder();
        var gk = badGuid.AddKind<TypeMismatchFact>("TypeMismatch");
        gk.AddProperty<int>("Id", PropertyFlags.Key);
        gk.AddProperty<byte[]>("Tag");
        var guidPath = temp.PathOf("guid.db");
        var guidDb = $"Data Source={guidPath}";
        await Assert.ThrowsAsync<ArgumentException>(() => badGuid.Open(guidDb, TestHandlers.Migrate, Ct));
    }

    [Fact]
    public async Task DerivedOverrideProperty_HasMatchingLeafCountAndByHandParity()
    {
        Assert.Equal(expected: 2, actual: CompositeLayout.GetLeafCount(typeof(DerivedOverrideFact)));

        using var temp = new TempFolder();
        var byHand = new FactsBuilder();
        var years = byHand.PartitionKey<Year>();
        var byHandKind = byHand.AddKind<DerivedOverrideFact>("DerivedOverride");
        byHandKind.AddProperty<int>("Id", PropertyFlags.Key);
        byHandKind.AddProperty<string>("Label");
        var byHandPath = temp.PathOf("override-byhand.db");
        var byHandConn = $"Data Source={byHandPath}";
        await using var engine = await byHand.Open(byHandConn, TestHandlers.Migrate, Ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using var part = await engine.OpenPartition(years, new Year(2026), openOpts, Ct);

        using (var cs = part.NewChangeSet())
        {
            cs.Record(new DerivedOverrideFact(id: 1, label: "alpha"));
            cs.Record(new DerivedOverrideFact(id: 2, label: "alpha"));
            await cs.Save(Ct);
        }

        var items = new List<Accessor<DerivedOverrideFact>>();
        await using var matchingFacts = part.QueryAllCurrent<DerivedOverrideFact>(Ct);
        await foreach (var item in matchingFacts)
        {
            items.Add(item);
        }

        Assert.Equal(2, items.Count);
        Assert.NotEqual(items[0], items[1]);
        var first = items[0].GetValue();
        var second = items[1].GetValue();
        Assert.Equal(1, first.Id);
        Assert.Equal("alpha", first.Label);
        Assert.Equal(2, second.Id);
        Assert.Equal("alpha", second.Label);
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
        FactKindBuilder<UlongEnumFact> enumKind = builder.AddKind<UlongEnumFact>("UlongEnumFact");
        enumKind.AddProperty<string>("Key", PropertyFlags.Key);
        enumKind.AddProperty<BigFlags>("Flags");

        await Assert.ThrowsAsync<ArgumentException>(() =>
            builder.Open($"Data Source={dbPath};Mode=ReadOnly", TestHandlers.Migrate, ct));

        // Builder is still mutable after failed Open.
        FactKindBuilder<CaseDistinctFact> caseKind = builder.AddKind<CaseDistinctFact>("CaseDistinct");
        caseKind.AddProperty<string>("Id", PropertyFlags.Key);
        caseKind.AddProperty<string>("id");
        Assert.Equal(expected: 2, actual: CompositeLayout.GetLeafCount(typeof(CaseDistinctFact)));

        await using FactsEngine engine = await builder.Open($"Data Source={dbPath}", TestHandlers.Migrate, ct);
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
        await using var facts = part.QueryAllCurrent<UlongEnumFact>(ct);
        await foreach (Accessor<UlongEnumFact> row in facts)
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
        await using var found = part.QueryAllCurrent<CaseDistinctFact>(ct);
        await foreach (Accessor<CaseDistinctFact> row in found)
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

    private static void RecordAny<T>(ChangeSet changes, T value) where T : notnull
    {
        changes.Record(value);
    }

    private static async Task<int> CountCurrentAsync(Partition partition, FactKind kind, CancellationToken ct)
    {
        int count = 0;
        await using var rows = partition.QueryAllCurrent(kind, ct);
        await foreach (Accessor _ in rows)
        {
            count++;
        }
        return count;
    }
}
