using System.Linq.Expressions;

namespace FactsLib.Tests;

/// <summary>Declaring output folders, as in chapters 10 and 20 of the guide.</summary>
public sealed class OutputFolderDeclarationTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task AKindWithoutAClassIsPublishedByTheIdOfItsFile()
    {
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<Year>();
        FactKind<Pdf> pdf = facts.Kind<Pdf>();
        var packageBuilder = facts.AddKind("Package");
        var student = packageBuilder.AddProperty<string>("Student", PropertyFlags.Key);
        var zip = packageBuilder.AddProperty<FactFile>("Zip");
        var letter = packageBuilder.AddOptionalProperty<FactFile>("Letter");
        FactKind package = packageBuilder;
        var pack = facts.Rule()
            .Producing(package)
            .Create("pack", version: 1);
        pack.Anchor("Pdf", pdf);
        OutputFolder documents = facts.OutputFolder("documents", folder =>
        {
            folder.Add(zip);
            folder.Add(letter);
        });
        var databasePath = temp.PathOf("facts.db");
        await using var engine = await facts.Open($"Data Source={databasePath}", TestHandlers.None, Ct);
        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
            OutputFolders =
            {
                [documents] = temp.PathOf("documents"),
            },
        };
        await using var year = await engine.OpenPartition(years, new Year(2026), options, Ct);
        using var changes = year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        var file = await FileDatabase.Write(files.CreateFile("ion.zip"), "ion");
        var fact = package
            .NewFact()
            .Set(student, "Ion")
            .Set(zip, file);
        changes.AddManualEntry(fact);
        await changes.Save(Ct);

        using var result = await year.Publish(documents, new PublishOptions(), Ct);

        var published = Assert.Single(result.Files);
        Assert.Equal(expected: PublishStatus.Added, actual: published.Status);
        var found = Assert.Single(published.Facts);
        Assert.Equal(expected: "Ion", actual: found.GetValue(student));
        Assert.Throws<InvalidCastException>(() => found.As<StudentPackage>());
    }

    [Fact]
    public void TheKindCanFollowFromTheProperty()
    {
        var facts = new FactsBuilder();
        facts.Kind<StudentPackage>();
        var builder = facts.OutputFolder("documents");

        builder.Add((StudentPackage p) => p.Zip);

        OutputFolder folder = builder;
        Assert.Equal(expected: "documents", actual: folder.Name);
    }

    [Fact]
    public void AFileCanBeAddedOnce()
    {
        var facts = new FactsBuilder();
        FactKind<StudentPackage> packages = facts.Kind<StudentPackage>();
        var folder = facts.OutputFolder("documents");
        Expression<Func<StudentPackage, FactFile?>> zip = package => package.Zip;
        folder.Add(packages, zip);

        Assert.Throws<InvalidOperationException>(() => folder.Add(packages, zip));
    }

    [Fact]
    public void TheSameNameIsTheSameFolder()
    {
        var facts = new FactsBuilder();

        OutputFolder first = facts.OutputFolder("documents");
        OutputFolder second = facts.OutputFolder("documents");

        Assert.Same(expected: first, actual: second);
    }

    private static FactFile? MakeFile(StudentPackage package) => package.Zip;

    [Fact]
    public void OnlyPropertiesCanBeAdded()
    {
        var facts = new FactsBuilder();
        FactKind<StudentPackage> packages = facts.Kind<StudentPackage>();
        var folder = facts.OutputFolder("documents");

        Expression<Func<StudentPackage, FactFile?>> file = package => MakeFile(package);

        Assert.Throws<ArgumentException>(() => folder.Add(packages, file));
    }

    [Fact]
    public void APropertyOfAnotherBuilderIsRefused()
    {
        var other = new FactsBuilder();
        var zip = other.AddKind("Package").AddProperty<FactFile>("Zip");
        var facts = new FactsBuilder();
        var folder = facts.OutputFolder("documents");

        Assert.ThrowsAny<Exception>(() => folder.Add(zip));
    }

    [Fact]
    public async Task AnInputKindCannotBePublished()
    {
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        facts.Kind<Pdf>();
        var folder = facts.OutputFolder("documents");
        folder.Add((Pdf pdf) => pdf.File);
        var databasePath = temp.PathOf("facts.db");

        await Assert.ThrowsAsync<ArgumentException>(
            () => facts.Open($"Data Source={databasePath}", TestHandlers.None, Ct));
    }
}
