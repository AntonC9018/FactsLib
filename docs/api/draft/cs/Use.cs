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

static class Use
{
    public static void Main() { }

    static async Task WithClasses(CancellationToken ct)
    {
        // Declaring and opening
        var facts = new FactsBuilder();
        InputFolder theses = facts.InputFolder("theses");
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<Pdf>();
        FactKind<Page> pages = facts.Kind<Page>();
        OptionalPropertyId<Page, string> scanner = pages.AddOptionalProperty<string>("Scanner");
        PropertyId<Page, int> dpi = pages.AddProperty<int>("Dpi");

        await using FactsEngine engine = await facts.Open("Data Source=facts.db", ct);
        if (engine.NeedsMigration)
        {
            await engine.Migrate(ct);
        }

        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        options.InputFolders[theses] = "/scans";
        await using Partition year = await engine.OpenPartition(years, new Year(2026), options, ct);

        // Recording
        FileContent file = await year.InputFile(theses, "ion.pdf", ct);
        using ChangeSet changes = year.NewChangeSet();
        changes.Record(new Pdf("ion.pdf", file), note: "first scan");
        changes.RecordRange(new List<Pdf>());
        changes.Rescan(new List<Pdf>());
        Pdf[] pdfArray = [];
        changes.Rescan(pdfArray);

        var ion = new Page(new PageKey("ion.pdf", 1), file);
        Fact<Page> page = pages.NewFact(ion)
            .Set(scanner, "Canon")
            .Set(dpi, 300);
        changes.Record(page.Set(scanner, null));
        changes.RecordRange(new List<Fact<Page>> { page });

        // Retracting
        changes.Retract(Pdf.NewKey("old.pdf"));
        FactKey<Pdf, string> a = Pdf.NewKey("a.pdf");
        FactKey<Pdf, string> b = Pdf.NewKey("b.pdf");
        changes.RetractRange([a, b]);
        changes.RetractRange([a, b], note: "junk");
        changes.RetractRange(new List<string>().Select(Pdf.NewKey), note: "junk");
        FactKey<Page> kept = Page.NewKey(new PageKey("ion.pdf", 1));
        FactKey any = kept;
        changes.Retract(kept);
        changes.Retract(any);
        ChangeCounts counts = await changes.Save(ct);

        // Reading: text, bytes, files and records in place; numbers as values
        await foreach (Accessor<Page> p in year.QueryCurrent<Page>(
            p => p.Key.Pdf == "ion.pdf" && Facts.GetValue(p, scanner) == "Canon" && Facts.GetValue(p, dpi) > 200,
            ct))
        {
            Accessor<string> pdf = p.Key.Pdf;
            int number = p.Key.Number;
            int resolution = p.GetValue(dpi);
            if (p.GetAccessor(scanner) is { } text)
            {
                Accessor<string> imagePath = p.Image.Path;
                Console.WriteLine($"{pdf} {number} {text} {resolution} {imagePath}");
            }

            string? copied = p.GetValue(scanner);
            page.Set(scanner, p.GetAccessor(scanner));
            page.Set(scanner, copied);
            changes.Retract(Page.NewKey(p.Key));
            Page independent = p.GetValue();
            FileContent image = p.Image.GetValue();
            string path = p.Key.Pdf.GetValue();
        }

        await foreach (Accessor<Pdf> p in year.QueryCurrent<Pdf>(p => p.File.Hash == file.Hash, ct))
        {
            changes.Retract(Pdf.NewKey(p.Path));
        }

        Filter<Page> canon = scanner.EqualTo("Canon") | scanner.IsMissing();
        await foreach (Accessor<Page> p in year.QueryCurrent(canon & dpi.EqualTo(300), ct))
        {
            Console.WriteLine(p);
        }

        await foreach (Accessor<Classification> c in year.QueryAllCurrent<Classification>(ct))
        {
            if (c.Name == null && c.Count > 2 && c.Type == DocType.Title)
            {
                Console.WriteLine(c);
            }
        }
    }

    static async Task WithoutClasses(CancellationToken ct)
    {
        var facts = new FactsBuilder();
        PartitionKey batches = facts.AddPartitionKey();
        PropertyId<int> batchYear = batches.AddProperty<int>("Year");
        PropertyId<string> faculty = batches.AddProperty<string>("Faculty");

        FactKind page = facts.AddKind("Page");
        PropertyId<string> pdf = page.AddProperty<string>("Pdf", PropertyFlags.Key);
        PropertyId<int> number = page.AddProperty<int>("Number", PropertyFlags.Key);
        PropertyId<FileContent> image = page.AddProperty<FileContent>("Image");
        OptionalPropertyId<FileContent> scan = page.AddOptionalProperty<FileContent>("Scan");
        PropertyId<DocType> type = page.AddProperty<DocType>("Type");
        OptionalPropertyId<string> name = page.AddOptionalProperty<string>("Name");
        OptionalPropertyId<int> count = page.AddOptionalProperty<int>("Count");
        PropertyId<byte[]> data = page.AddProperty<byte[]>("Data");
        OptionalPropertyId<byte[]> extra = page.AddOptionalProperty<byte[]>("Extra");
        PropertyId<Hash<string>> secret = page.AddProperty<Hash<string>>("Secret");
        PropertyId<Guid> batch = page.AddProperty<Guid>("Batch");
        PropertyId<DateOnly> due = page.AddProperty<DateOnly>("Due");

        await using FactsEngine engine = await facts.Open("Data Source=facts.db", ct);
        PartitionKeyBuilder cs2026 = batches.NewKey()
            .Set(batchYear, 2026)
            .Set(faculty, "CS");
        await using Partition year = await engine.OpenPartition(cs2026, new PartitionOptions(), ct);
        FileContent file = await year.InputFile(facts.InputFolder("theses"), "ion.pdf", ct);

        Fact fact = page.NewFact()
            .Set(pdf, "ion.pdf")
            .Set(number, 1)
            .Set(image, file)
            .Set(scan, null)
            .Set(type, DocType.Title)
            .Set(name, "Ion")
            .Set(name, null)
            .Set(count, 1)
            .Set(count, null)
            .Set(data, [1, 2])
            .Set(extra, null)
            .Set(secret, Hash.Of("Ivanov"))
            .Set(batch, Guid.Empty)
            .Set(due, DateOnly.Parse("2026-12-20"));

        using ChangeSet changes = year.NewChangeSet();
        changes.Record(fact);
        changes.RecordRange([fact, fact]);
        Fact[] factArray = [fact];
        changes.RecordRange(factArray);
        changes.RecordRange(new List<Fact> { fact });
        changes.Rescan(page, []);
        FactKeyBuilder key = page.NewKey()
            .Set(pdf, "ion.pdf")
            .Set(number, 1);
        changes.Retract(key);
        var keys = new List<FactKey> { key };
        changes.RetractRange(keys);
        FactKey[] keyArray = [key];
        changes.RetractRange(keyArray);
        await changes.Save(ct);

        Filter titled = type.EqualTo(DocType.Title) & name.EqualTo("Ion");
        Filter same = image.EqualTo(file.Hash) | name.IsMissing();
        await foreach (Accessor a in year.QueryCurrent(page, titled | same, ct))
        {
            int n = a.GetValue(number);
            int? c = a.GetValue(count);
            string? copied = a.GetValue(name);
            Accessor<string> path = a.GetAccessor(pdf);
            if (a.GetAccessor(name) is { } text)
            {
                Console.WriteLine($"{n} {c} {copied} {text} {path.Utf8.Length}");
            }

            fact.Set(pdf, path)
                .Set(image, a.GetAccessor(image))
                .Set(name, a.GetAccessor(name));
            Hash<string> h = Hash.Of(path);
            Hash<byte[]> b = Hash.Of(a.GetAccessor(data));
            Fingerprint<string> f = Fingerprint.Of(path);
            Fingerprint<byte[]> g = Fingerprint.Of("x"u8);
        }

        await using Stream big = Stream.Null;
        Hash<byte[]> whole = await Hash.Of(big, ct);
        Fingerprint<byte[]> part = await Fingerprint.Of(big, ct);
    }
}
