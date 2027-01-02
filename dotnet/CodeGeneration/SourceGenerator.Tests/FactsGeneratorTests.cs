using System.Collections.Immutable;
using FactsLib.CodeGeneration.Testing;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;

namespace FactsLib.SourceGenerator.Tests;

public sealed class FactsGeneratorTests
{
    private const string UseSource = """
        using FactsLib;

        [FactKind]
        sealed record Pdf([FactKey] string Path, FactFile File);

        [FactKind]
        sealed record Page([FactKey] PageKey Key, FactFile Image);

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
                FactKind<Pdf> pdfs = facts.Kind<Pdf>();
                FactKindBuilder<Page> pagesBuilder = facts.Kind<Page>();
                OptionalPropertyId<Page, string> scanner = pagesBuilder.AddOptionalProperty<string>("Scanner");
                PropertyId<Page, int> dpi = pagesBuilder.AddProperty<int>("Dpi");
                FactKind<Page> pages = pagesBuilder;

                var handlers = new OpenHandlers
                {
                    OnMigrationNeeded = (migration, token) => migration.Migrate(token),
                    OnFilesFolderMissing = (files, token) => files.CreateFolder(token),
                };
                await using FactsEngine engine = await facts.Open("Data Source=facts.db", handlers, ct);

                var options = new PartitionOptions
                {
                    Mode = PartitionMode.OpenOrCreate,
                };
                options.InputFolders[theses] = "/scans";
                await using Partition year = await engine.OpenPartition(years, new Year(2026), options, ct);

                // Recording
                FactFile file = await year.InputFile(theses, "ion.pdf", ct);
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
                Filter<Page> scanned = pages.Filter(
                    p => p.Key.Pdf == "ion.pdf" && Facts.GetValue(p, scanner) == "Canon" && Facts.GetValue(p, dpi) > 200);
                await foreach (Accessor<Page> p in year.QueryCurrent(scanned, ct))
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
                    FactFile image = p.Image.GetValue();
                    string path = p.Key.Pdf.GetValue();
                }

                await foreach (Accessor<Pdf> p in year.QueryCurrent(pdfs.Filter(p => p.File.Hash == file.Hash), ct))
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
                PartitionKeyBuilder batchesBuilder = facts.AddPartitionKey();
                PropertyId<int> batchYear = batchesBuilder.AddProperty<int>("Year");
                PropertyId<string> faculty = batchesBuilder.AddProperty<string>("Faculty");
                PartitionKey batches = batchesBuilder;

                FactKindBuilder pageBuilder = facts.AddKind("Page");
                PropertyId<string> pdf = pageBuilder.AddProperty<string>("Pdf", PropertyFlags.Key);
                PropertyId<int> number = pageBuilder.AddProperty<int>("Number", PropertyFlags.Key);
                PropertyId<FactFile> image = pageBuilder.AddProperty<FactFile>("Image");
                OptionalPropertyId<FactFile> scan = pageBuilder.AddOptionalProperty<FactFile>("Scan");
                PropertyId<DocType> type = pageBuilder.AddProperty<DocType>("Type");
                OptionalPropertyId<string> name = pageBuilder.AddOptionalProperty<string>("Name");
                OptionalPropertyId<int> count = pageBuilder.AddOptionalProperty<int>("Count");
                PropertyId<byte[]> data = pageBuilder.AddProperty<byte[]>("Data");
                OptionalPropertyId<byte[]> extra = pageBuilder.AddOptionalProperty<byte[]>("Extra");
                PropertyId<Hash<string>> secret = pageBuilder.AddProperty<Hash<string>>("Secret");
                PropertyId<Guid> batch = pageBuilder.AddProperty<Guid>("Batch");
                PropertyId<DateOnly> due = pageBuilder.AddProperty<DateOnly>("Due");
                FactKind page = pageBuilder;

                var handlers = new OpenHandlers
                {
                    OnMigrationNeeded = (migration, token) => migration.Migrate(token),
                    OnFilesFolderMissing = (files, token) => files.CreateFolder(token),
                };
                await using FactsEngine engine = await facts.Open("Data Source=facts.db", handlers, ct);
                PartitionKeyValueBuilder cs2026 = batches.NewKey()
                    .Set(batchYear, 2026)
                    .Set(faculty, "CS");
                await using Partition year = await engine.OpenPartition(cs2026, new PartitionOptions(), ct);
                FactFile file = await year.InputFile(facts.InputFolder("theses"), "ion.pdf", ct);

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
                        Console.WriteLine($"{n} {c} {copied} {text} {path.GetRawUtf8().Length}");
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
        """;

    [Fact]
    public void UseExample_GeneratesAndCompilesWithoutErrors()
    {
        GeneratorRunOutput run = CompilationHelper.RunGenerator(UseSource);
        CSharpCompilation output = run.OutputCompilation;
        ImmutableArray<Diagnostic> genDiags = run.GeneratorDiagnostics;
        string? generated = run.GeneratedSource;

        Assert.Empty(genDiags);
        Assert.NotNull(generated);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(output.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{generated}");

        // Verify expected shape declarations and registrations.
        Assert.Contains("FactShape<global::Pdf>", generated);
        Assert.Contains("FactShape<global::Page>", generated);
        Assert.Contains("FactShape<global::Classification>", generated);
        Assert.Contains("NestedShape<global::PageKey>", generated);
        Assert.Contains("PartitionKeyShape<global::Year>", generated);
        Assert.Contains("p.Add<string>(\"Key.Pdf\", global::FactsLib.PropertyFlags.Key);", generated);
        Assert.Contains("p.Add<int>(\"Key.Number\", global::FactsLib.PropertyFlags.Key);", generated);
        Assert.Contains("p.Add<global::FactsLib.FactFile>(\"Image\", global::FactsLib.PropertyFlags.None);", generated);
        Assert.Contains("p.AddOptional<string>(\"Name\");", generated);
        Assert.Contains("p.AddOptional<int>(\"Count\");", generated);
        Assert.Contains("ModuleInitializer", generated);
    }

    [Fact]
    public void Accessibility_MatchesFactTypeAccessibility()
    {
        const string source = """
            using FactsLib;

            namespace Sample;

            [FactKind]
            public sealed record PublicFact([FactKey] int Id, string Name);

            [FactKind]
            internal sealed record InternalFact([FactKey] int Id, string Name);
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        CSharpCompilation output = run.OutputCompilation;
        ImmutableArray<Diagnostic> genDiags = run.GeneratorDiagnostics;
        string? generated = run.GeneratedSource;

        Assert.Empty(genDiags);
        Assert.NotNull(generated);
        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(output.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.Empty(errors);

        Assert.Contains("public static class FactsLibGeneratedExtensions_", generated);
        Assert.Contains("internal static class FactsLibGeneratedExtensions_", generated);
    }

    [Fact]
    public void Namespaces_NamedNestedAndGlobal_CompileCleanly()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            public sealed record GlobalFact([FactKey] string Id, int Count);

            namespace MyApp.Domain
            {
                public sealed class Outer
                {
                    [FactKind]
                    public sealed record NestedFact([FactKey] long Id, InnerKey Meta);

                    public readonly record struct InnerKey(string Code, int Version);
                }
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        CSharpCompilation output = run.OutputCompilation;
        ImmutableArray<Diagnostic> genDiags = run.GeneratorDiagnostics;
        string? generated = run.GeneratedSource;

        Assert.Empty(genDiags);
        Assert.NotNull(generated);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(output.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{generated}");

        Assert.Contains("namespace MyApp.Domain", generated);
        Assert.Contains("global::GlobalFact", generated);
        Assert.Contains("global::MyApp.Domain.Outer.NestedFact", generated);
        Assert.Contains("global::MyApp.Domain.Outer.InnerKey", generated);
    }

    [Fact]
    public void MultipleKeysAndObjectInitializer_GenerateTupleKeyAndInitializer()
    {
        const string source = """
            using FactsLib;

            namespace Sample;

            [FactKind]
            public sealed class MultiKeyFact
            {
                [FactKey]
                public required string Tenant { get; init; }

                [FactKey]
                public required int Number { get; init; }

                public DateOnly Date { get; init; }
                public Guid? CorrelationId { get; init; }
                public Hash<string>? Digest { get; init; }
                public Fingerprint<byte[]>? Print { get; init; }
                public byte[]? Payload { get; init; }
            }

            public static class Caller
            {
                public static void Test()
                {
                    FactKey<MultiKeyFact, (string, int)> key = MultiKeyFact.NewKey("acme", 42);
                    _ = key;
                }
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        CSharpCompilation output = run.OutputCompilation;
        ImmutableArray<Diagnostic> genDiags = run.GeneratorDiagnostics;
        string? generated = run.GeneratedSource;

        Assert.Empty(genDiags);
        Assert.NotNull(generated);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(output.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{generated}");

        Assert.Contains(expectedSubstring: "KeyShape<(string, int)>", actualString: generated);
        Assert.Contains(expectedSubstring: "NewKey(string tenant, int number)", actualString: generated);
    }

    [Fact]
    public void NestedInPlaceKeyInsideNamespace_CompilesCleanly()
    {
        const string source = """
            using FactsLib;

            namespace Sample.Domain;

            [FactKind]
            public sealed record Page([FactKey] PageKey Key, string Title);

            public readonly record struct PageKey(string Pdf, int Number);
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(
            run.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{run.GeneratedSource}");
    }

    [Fact]
    public void FactKindUsedAsNestedProperty_EmitsAccessorExtensionsOnceAndRegistersBothShapes()
    {
        const string source = """
            using FactsLib;

            namespace Sample;

            [FactKind]
            public sealed record Child([FactKey] int Id, string Label);

            [FactKind]
            public sealed record Parent([FactKey] int Id, Child Detail);
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(
            run.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{run.GeneratedSource}");

        string generated = run.GeneratedSource.Replace("\r\n", "\n");
        Assert.Contains("FactShape<global::Sample.Child>.Register(", generated);
        Assert.Contains("NestedShape<global::Sample.Child>.Register(", generated);

        const string childAccessorHeader = "extension(global::FactsLib.Accessor<global::Sample.Child> a)";
        int firstIndex = generated.IndexOf(childAccessorHeader, StringComparison.Ordinal);
        Assert.True(firstIndex >= 0, $"Expected '{childAccessorHeader}' in generated source:\n{generated}");
        int secondIndex = generated.IndexOf(childAccessorHeader, firstIndex + 1, StringComparison.Ordinal);
        Assert.Equal(-1, secondIndex);
    }

    [Fact]
    public void GetterOnlyPropertyWithObjectInitializer_IsSkippedAndCompilesCleanly()
    {
        const string source = """
            using FactsLib;

            namespace Sample;

            [FactKind]
            public sealed class WithGetterOnly
            {
                [FactKey]
                public int Id { get; init; }
                public int Constant { get; } = 7;
                public readonly int ReadOnlyField = 9;
            }

            [FactKind]
            public sealed class WithCtorGetterOnly
            {
                [FactKey]
                public int Id { get; }
                public string Name { get; }
                public int Constant { get; } = 7;

                public WithCtorGetterOnly(int id, string name)
                {
                    Id = id;
                    Name = name;
                }
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(
            run.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{run.GeneratedSource}");

        string generated = run.GeneratedSource.Replace("\r\n", "\n");
        Assert.DoesNotContain("Constant", generated);
        Assert.DoesNotContain("ReadOnlyField", generated);
        Assert.Contains("p.Add<string>(\"Name\", global::FactsLib.PropertyFlags.None);", generated);
    }

    [Fact]
    public void ConstructorParameterTypeAndModeMismatch_SelectsCompatibleConstructor()
    {
        const string source = """
            using FactsLib;

            namespace Sample;

            [FactKind]
            public sealed class Entry
            {
                [FactKey]
                public int Id { get; init; }

                public Entry()
                {
                }

                public Entry(string id)
                {
                }
            }

            [FactKind]
            public sealed class EntryWithRef
            {
                [FactKey]
                public int Id { get; init; }

                public EntryWithRef()
                {
                }

                public EntryWithRef(ref int id)
                {
                    Id = id;
                }
            }

            [FactKind]
            public sealed class EntryWithOut
            {
                [FactKey]
                public int Id { get; init; }

                public EntryWithOut()
                {
                }

                public EntryWithOut(out int id)
                {
                    id = 0;
                    Id = id;
                }
            }

            [FactKind]
            public sealed class EntryWithIn
            {
                [FactKey]
                public int Id { get; }

                public EntryWithIn(in int id)
                {
                    Id = id;
                }
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(
            run.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{run.GeneratedSource}");

        string generated = run.GeneratedSource.Replace("\r\n", "\n");
        Assert.DoesNotContain("return new global::Sample.Entry(", generated);
        Assert.Contains("return new global::Sample.Entry\n", generated);
        Assert.DoesNotContain("return new global::Sample.EntryWithRef(", generated);
        Assert.Contains("return new global::Sample.EntryWithRef\n", generated);
        Assert.DoesNotContain("return new global::Sample.EntryWithOut(", generated);
        Assert.Contains("return new global::Sample.EntryWithOut\n", generated);
        Assert.Contains("return new global::Sample.EntryWithIn(", generated);
    }

    [Fact]
    public void NewHiddenMembers_UseDerivedDeclaration()
    {
        const string source = """
            using FactsLib;

            namespace Sample;

            public class BaseEntry
            {
                public int Value { get; set; }
                public int Field;
            }

            [FactKind]
            public sealed class DerivedEntry : BaseEntry
            {
                [FactKey]
                public int Id { get; init; }

                public new string Value { get; set; } = "";
                public new string Field = "";
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(
            run.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{run.GeneratedSource}");

        string generated = run.GeneratedSource.Replace("\r\n", "\n");
        Assert.Contains(
            expectedSubstring: "p.Add<string>(\"Value\", global::FactsLib.PropertyFlags.None);",
            actualString: generated);
        Assert.Contains(
            expectedSubstring: "p.Add<string>(\"Field\", global::FactsLib.PropertyFlags.None);",
            actualString: generated);
        Assert.DoesNotContain(
            expectedSubstring: "p.Add<int>(\"Value\"",
            actualString: generated);
        Assert.DoesNotContain(
            expectedSubstring: "p.Add<int>(\"Field\"",
            actualString: generated);
    }

    [Fact]
    public void CaseSensitiveMembers_EmitDistinctLeavesAndReadWriteIndependently()
    {
        const string source = """
            using FactsLib;

            namespace Sample;

            public sealed class CaseSensitiveNested
            {
                public int Id { get; init; }
                public int id { get; init; }
            }

            [FactKind]
            public sealed class CaseSensitiveInit
            {
                [FactKey]
                public int Id { get; init; }
                public int id { get; init; }
                public required CaseSensitiveNested Detail { get; init; }
            }

            [FactKind]
            public sealed class CaseSensitiveCtor
            {
                [FactKey]
                public int Id { get; }
                [FactKey]
                public int id { get; }

                public CaseSensitiveCtor(int Id, int id)
                {
                    this.Id = Id;
                    this.id = id;
                }
            }

            public static class CaseSensitiveCaller
            {
                public static void Use(Accessor<CaseSensitiveInit> init, Accessor<CaseSensitiveCtor> ctor)
                {
                    int a = init.Id;
                    int b = init.id;
                    int c = init.Detail.Id;
                    int d = init.Detail.id;
                    int e = ctor.Id;
                    int f = ctor.id;
                    FactKey<CaseSensitiveCtor, (int, int)> key = CaseSensitiveCtor.NewKey(1, 2);
                    _ = (a, b, c, d, e, f, key);
                }
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(
            run.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{run.GeneratedSource}");

        string generated = run.GeneratedSource.Replace("\r\n", "\n");
        Assert.Contains(expectedSubstring: "p.Add<int>(\"Id\", global::FactsLib.PropertyFlags.Key);", actualString: generated);
        Assert.Contains(expectedSubstring: "p.Add<int>(\"id\", global::FactsLib.PropertyFlags.None);", actualString: generated);
        Assert.Contains(expectedSubstring: "p.Add<int>(\"Detail.Id\", global::FactsLib.PropertyFlags.None);", actualString: generated);
        Assert.Contains(expectedSubstring: "p.Add<int>(\"Detail.id\", global::FactsLib.PropertyFlags.None);", actualString: generated);
        Assert.Contains(expectedSubstring: "t.Set(0, v.Id);", actualString: generated);
        Assert.Contains(expectedSubstring: "t.Set(1, v.id);", actualString: generated);
        Assert.Contains(expectedSubstring: "t.Set(2, v.Detail.Id);", actualString: generated);
        Assert.Contains(expectedSubstring: "t.Set(3, v.Detail.id);", actualString: generated);
        Assert.Contains(expectedSubstring: "Id = global::FactsLib.Generated.Parts.GetValueAt<global::Sample.CaseSensitiveInit, int>(s, 0),", actualString: generated);
        Assert.Contains(expectedSubstring: "id = global::FactsLib.Generated.Parts.GetValueAt<global::Sample.CaseSensitiveInit, int>(s, 1),", actualString: generated);
        Assert.Contains(expectedSubstring: "Id = global::FactsLib.Generated.Parts.GetValueAt<global::Sample.CaseSensitiveNested, int>(s, 0),", actualString: generated);
        Assert.Contains(expectedSubstring: "id = global::FactsLib.Generated.Parts.GetValueAt<global::Sample.CaseSensitiveNested, int>(s, 1),", actualString: generated);
        Assert.Contains(expectedSubstring: "return new global::Sample.CaseSensitiveCtor(global::FactsLib.Generated.Parts.GetValueAt<global::Sample.CaseSensitiveCtor, int>(s, 0), global::FactsLib.Generated.Parts.GetValueAt<global::Sample.CaseSensitiveCtor, int>(s, 1));", actualString: generated);
        Assert.Contains(expectedSubstring: "NewKey(int id, int id_1)", actualString: generated);
    }

    [Fact]
    public void KeywordNamespace_EscapesNamespaceAndCompilesCleanly()
    {
        const string source = """
            using FactsLib;

            namespace MyApp.@event;

            [FactKind]
            public sealed record EventFact([FactKey] int Id, string Name);
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(
            run.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{run.GeneratedSource}");

        Assert.Contains(
            expectedSubstring: "namespace MyApp.@event",
            actualString: run.GeneratedSource,
            comparisonType: StringComparison.Ordinal);
        Assert.Contains(
            expectedSubstring: "global::MyApp.@event.EventFact",
            actualString: run.GeneratedSource,
            comparisonType: StringComparison.Ordinal);
    }

    [Fact]
    public void MultiAssemblyExtensionClasses_UseDistinctDeterministicNamesAndCompileTogether()
    {
        const string sourceA = """
            using FactsLib;

            namespace Shared.Facts;

            [FactKind]
            public sealed record FactA([FactKey] int Id, string Label);
            """;

        const string sourceB = """
            using FactsLib;

            namespace Shared.Facts;

            [FactKind]
            public sealed record FactB([FactKey] int Id, string Label);
            """;

        const string sourceC = """
            using FactsLib;
            using Shared.Facts;

            public static class Consumer
            {
                public static void Use(Accessor<FactA> a, Accessor<FactB> b)
                {
                    FactKey<FactA, int> ka = FactA.NewKey(1);
                    FactKey<FactB, int> kb = FactB.NewKey(2);
                    Accessor<string> la = a.Label;
                    Accessor<string> lb = b.Label;
                    _ = (ka, kb, la, lb);
                }
            }
            """;

        CancellationToken ct = TestContext.Current.CancellationToken;
        CompiledAssembly assemblyA1 = CompileWithGenerator("FactsLibMultiAsmA", sourceA);
        CompiledAssembly assemblyA2 = CompileWithGenerator("FactsLibMultiAsmA", sourceA);
        CompiledAssembly assemblyB = CompileWithGenerator("FactsLibMultiAsmB", sourceB);

        string classNameA = ExtractExtensionClassName(assemblyA1.Generated);
        string classNameA2 = ExtractExtensionClassName(assemblyA2.Generated);
        string classNameB = ExtractExtensionClassName(assemblyB.Generated);

        Assert.Equal(expected: classNameA, actual: classNameA2);
        Assert.NotEqual(expected: classNameA, actual: classNameB);
        Assert.DoesNotContain(expectedSubstring: "FactsLibGeneratedExtensions_0", actualString: assemblyA1.Generated, comparisonType: StringComparison.Ordinal);
        Assert.DoesNotContain(expectedSubstring: "FactsLibGeneratedExtensions_0", actualString: assemblyB.Generated, comparisonType: StringComparison.Ordinal);

        using var streamA = new MemoryStream();
        using var streamB = new MemoryStream();
        var emitA = assemblyA1.Output.Emit(streamA, cancellationToken: ct);
        var emitB = assemblyB.Output.Emit(streamB, cancellationToken: ct);
        string emitAErrors = string.Join("\n", CompilationHelper.GetErrors(emitA.Diagnostics));
        string emitBErrors = string.Join("\n", CompilationHelper.GetErrors(emitB.Diagnostics));
        Assert.True(emitA.Success, emitAErrors);
        Assert.True(emitB.Success, emitBErrors);

        CSharpCompilation consumerBase = CompilationHelper.CreateCompilation(sourceC);
        MetadataReference refA = MetadataReference.CreateFromImage(streamA.ToArray());
        MetadataReference refB = MetadataReference.CreateFromImage(streamB.ToArray());
        CSharpCompilation consumer = consumerBase.AddReferences(refA, refB);
        ImmutableArray<Diagnostic> consumerErrors = CompilationHelper.GetErrors(consumer.GetDiagnostics(ct));
        string consumerErrorText = string.Join("\n", consumerErrors);
        Assert.True(
            consumerErrors.IsEmpty,
            $"Expected zero compilation errors in consumer assembly but got:\n{consumerErrorText}");
    }

    [Fact]
    public void RequiredMembers_WithAndWithoutSetsRequiredMembers_CompileCleanly()
    {
        const string source = """
            using System.Diagnostics.CodeAnalysis;
            using FactsLib;

            namespace Sample;

            [FactKind]
            public sealed class RequiredCtorWithoutAttr
            {
                [FactKey]
                public required int Id { get; init; }
                public required string Name { get; init; }

                public RequiredCtorWithoutAttr(int id)
                {
                    Id = id;
                }
            }

            [FactKind]
            public sealed class RequiredCtorWithAttr
            {
                [FactKey]
                public required int Id { get; init; }
                public required string Name { get; init; }

                [SetsRequiredMembers]
                public RequiredCtorWithAttr(int id, string name)
                {
                    Id = id;
                    Name = name;
                }
            }

            [FactKind]
            public sealed class RequiredDefaultWithAttrAndUnreadable
            {
                [FactKey]
                public int Id { get; init; }
                public required string Secret { private get; init; }

                [SetsRequiredMembers]
                public RequiredDefaultWithAttrAndUnreadable()
                {
                    Secret = "ok";
                }
            }

            [FactKind]
            public sealed record RecordWithRequiredOverride([FactKey] int Id, string Name)
            {
                public required string Name { get; init; } = Name;
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(
            run.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{run.GeneratedSource}");

        string generated = run.GeneratedSource.Replace("\r\n", "\n");
        Assert.Contains(
            expectedSubstring: "Id = global::FactsLib.Generated.Parts.GetValueAt<global::Sample.RequiredCtorWithoutAttr, int>(s, 0),",
            actualString: generated,
            comparisonType: StringComparison.Ordinal);
        Assert.Contains(
            expectedSubstring: "Name = global::FactsLib.Generated.Parts.GetAccessorAt<global::Sample.RequiredCtorWithoutAttr, string>(s, 1).GetValue(),",
            actualString: generated,
            comparisonType: StringComparison.Ordinal);
        Assert.DoesNotContain(
            expectedSubstring: "Id = global::FactsLib.Generated.Parts.GetValueAt<global::Sample.RequiredCtorWithAttr, int>(s, 0),",
            actualString: generated,
            comparisonType: StringComparison.Ordinal);
        Assert.Contains(
            expectedSubstring: "Name = global::FactsLib.Generated.Parts.GetAccessorAt<global::Sample.RecordWithRequiredOverride, string>(s, 1).GetValue(),",
            actualString: generated,
            comparisonType: StringComparison.Ordinal);
    }

    [Fact]
    public void MultiLevelOptionalPaths_CompileCleanly()
    {
        const string source = """
            using FactsLib;

            namespace Sample;

            public sealed class InnerClass
            {
                public required string Code { get; init; }
                public int Count { get; init; }
            }

            public sealed class MidClass
            {
                public required InnerClass Inner { get; init; }
            }

            public readonly record struct InnerStruct(string Code, int Count);

            public readonly record struct MidStruct(InnerStruct Inner);

            public sealed class ClassWithOptionalStruct
            {
                public InnerStruct? Inner { get; init; }
            }

            public sealed class ClassWithDeepStruct
            {
                public required MidStruct Deep { get; init; }
            }

            public readonly record struct StructWithOptionalClass(ClassWithDeepStruct? Inner);

            [FactKind]
            public sealed class MultiLevelOptionalFact
            {
                [FactKey]
                public int Id { get; init; }
                public MidClass? OptClass { get; init; }
                public MidStruct? OptStruct { get; init; }
                public required ClassWithOptionalStruct ReqClassOptStruct { get; init; }
                public StructWithOptionalClass? OptStructOptClass { get; init; }
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(
            run.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{run.GeneratedSource}");

        string generated = run.GeneratedSource.Replace("\r\n", "\n");
        Assert.Contains(expectedSubstring: "v.OptClass?.Inner.Code", actualString: generated, comparisonType: StringComparison.Ordinal);
        Assert.Contains(expectedSubstring: "v.OptStruct?.Inner.Code", actualString: generated, comparisonType: StringComparison.Ordinal);
        Assert.Contains(expectedSubstring: "v.ReqClassOptStruct.Inner?.Code", actualString: generated, comparisonType: StringComparison.Ordinal);
        Assert.Contains(expectedSubstring: "v.OptStructOptClass?.Inner?.Deep.Inner.Code", actualString: generated, comparisonType: StringComparison.Ordinal);
    }

    [Fact]
    public void OverrideAndPrimaryCtorFactKeys_RecognizeKeysAndCompileCleanly()
    {
        const string source = """
            using FactsLib;

            namespace Sample;

            public class BaseNoKey
            {
                public virtual int Id { get; init; }
                public string Name { get; init; } = "";
            }

            [FactKind]
            public sealed class DerivedOverrideKey : BaseNoKey
            {
                [FactKey]
                public override int Id { get; init; }
            }

            public class BaseWithKey
            {
                [FactKey]
                public virtual int Id { get; set; }
                public string Name { get; init; } = "";
            }

            [FactKind]
            public sealed class DerivedInheritsKey : BaseWithKey
            {
                public override int Id { get; set; }
            }

            [FactKind]
            public sealed record RecordPrimaryKeyWithExtraCtor([FactKey] int Id, string Name)
            {
                public int Extra { get; init; }

                public RecordPrimaryKeyWithExtraCtor(int id, string name, int extra)
                    : this(id, name)
                {
                    Extra = extra;
                }
            }

            [FactKind]
            public sealed class ClassPrimaryKeyWithExtraCtor([FactKey] int id, string name)
            {
                public int Id { get; } = id;
                public string Name { get; } = name;
                public int Extra { get; }

                public ClassPrimaryKeyWithExtraCtor(int id, string name, int extra)
                    : this(id, name)
                {
                    Extra = extra;
                }
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(
            run.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{run.GeneratedSource}");

        string generated = run.GeneratedSource.Replace("\r\n", "\n");
        Assert.Contains(expectedSubstring: "FactShape<global::Sample.DerivedOverrideKey>", actualString: generated, comparisonType: StringComparison.Ordinal);
        Assert.Contains(expectedSubstring: "FactShape<global::Sample.DerivedInheritsKey>", actualString: generated, comparisonType: StringComparison.Ordinal);
        Assert.Contains(expectedSubstring: "FactShape<global::Sample.RecordPrimaryKeyWithExtraCtor>", actualString: generated, comparisonType: StringComparison.Ordinal);
        Assert.Contains(expectedSubstring: "FactShape<global::Sample.ClassPrimaryKeyWithExtraCtor>", actualString: generated, comparisonType: StringComparison.Ordinal);
    }

    [Fact]
    public void InaccessibleAndRefLikePartitionKeys_EmitNoShape()
    {
        const string source = """
            using FactsLib;

            file enum FileEnum
            {
                A = 1,
            }

            file readonly record struct FileKey(int Value);

            public readonly record struct Wrapper<T>(T Value);

            public ref struct RefKey
            {
                public int Value { get; init; }
            }

            public sealed class Holder
            {
                private enum PrivateEnum
                {
                    A = 1,
                }

                private readonly record struct PrivateItem(int Value);

                private sealed class PrivateContainer
                {
                    public enum NestedEnum
                    {
                        A = 1,
                    }
                }

                public static void Use(FactsBuilder facts)
                {
                    facts.PartitionKey<PrivateEnum>();
                    facts.PartitionKey<FileEnum>();
                    facts.PartitionKey<PrivateContainer.NestedEnum>();
                    facts.PartitionKey<FileKey>();
                    facts.PartitionKey<Wrapper<PrivateItem>>();
                    facts.PartitionKey<RefKey>();
                }
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.Null(run.GeneratedSource);
    }

    private readonly record struct CompiledAssembly(CSharpCompilation Output, string Generated);

    private static CompiledAssembly CompileWithGenerator(string assemblyName, string source)
    {
        CSharpCompilation template = CompilationHelper.CreateCompilation(source);
        CSharpCompilation input = CSharpCompilation.Create(
            assemblyName: assemblyName,
            syntaxTrees: template.SyntaxTrees,
            references: template.References,
            options: template.Options);
        var generator = new FactsGenerator();
        GeneratorDriver driver = CSharpGeneratorDriver.Create(
            generators: [generator.AsSourceGenerator()],
            parseOptions: CompilationHelper.ParseOptions);
        driver = driver.RunGeneratorsAndUpdateCompilation(
            compilation: input,
            outputCompilation: out Compilation output,
            diagnostics: out ImmutableArray<Diagnostic> diagnostics);
        Assert.Empty(diagnostics);
        SyntaxTree tree = Assert.Single(driver.GetRunResult().GeneratedTrees);
        string text = tree
            .GetText()
            .ToString();
        return new CompiledAssembly((CSharpCompilation) output, text);
    }

    private static string ExtractExtensionClassName(string generated)
    {
        const string marker = "public static class ";
        int start = generated.IndexOf(marker, StringComparison.Ordinal);
        Assert.True(start >= 0, $"Expected extension class declaration in:\n{generated}");
        int nameStart = start + marker.Length;
        int nameEnd = generated.IndexOfAny(['\r', '\n', ' '], nameStart);
        return generated.Substring(startIndex: nameStart, length: nameEnd - nameStart);
    }
}
