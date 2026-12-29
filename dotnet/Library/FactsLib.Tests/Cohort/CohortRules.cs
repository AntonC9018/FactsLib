namespace FactsLib.Tests.Cohort;

/// <summary>A student who hands in documents.</summary>
[FactKind]
public sealed record Student([FactKey] int Id, string Name, string TitleRo, string TitleRu);

[FactKind]
public sealed record ThesisPdf([FactKey] string Path, FactFile File);

[FactKind]
public sealed record Scan([FactKey] string Path, FactFile File);

/// <summary>What the title page of a thesis says.</summary>
[FactKind]
public sealed record ThesisAuthor([FactKey] string Thesis, string Name);

[FactKind]
public sealed record ThesisOwner([FactKey] string Thesis, int Student);

[FactKind]
public sealed record Page([FactKey] PageKey Key, FactFile Image);

/// <summary>What OCR found on a page.</summary>
[FactKind]
public sealed record PageText(
    [FactKey] PageKey Page,
    PageKind Kind,
    PageLanguage? Language,
    string? Name,
    string? Title);

[FactKind]
public sealed record PageOwner([FactKey] PageKey Page, int Student);

/// <param name="Student">The id of the student.</param>
/// <param name="Missing">The names of the documents without which there is no ZIP, or empty if there is one.</param>
[FactKind]
public sealed record Completeness([FactKey] int Student, string Missing);

[FactKind]
public sealed record Package([FactKey] int Student, FactFile Zip);

public sealed record SplitInputs(Scan Scan);

public sealed record ReadPageInputs(Page Page);

public sealed record ReadThesisInputs(ThesisPdf Thesis);

public sealed record AssignThesisInputs(ThesisAuthor Author, FactCollection<Student> Students);

public sealed record AssignPagesInputs(
    Scan Scan,
    FactCollection<Page> Pages,
    FactCollection<PageText> Texts,
    FactCollection<Student> Students);

public sealed record PackInputs(
    Student Student,
    ThesisOwner? ThesisOwner,
    ThesisPdf? Thesis,
    FactCollection<PageOwner> Owners,
    FactCollection<PageText> Texts,
    FactCollection<Page> Pages);

public sealed record PackOutputs(Completeness Completeness, Package? Package);

/// <summary>
/// The pipeline of an application that makes one ZIP for each student, from scanned forms and a PDF of the thesis.
/// </summary>
internal sealed class CohortRules
{
    internal CohortRules(FactsBuilder facts)
    {
        Years = facts.PartitionKey<Year>();
        Scans = facts.InputFolder("scans");
        Theses = facts.InputFolder("theses");
        facts.Kind<Student>();
        facts.Kind<ThesisPdf>();
        facts.Kind<Scan>();
        facts.Kind<ThesisAuthor>();
        facts.Kind<ThesisOwner>();
        facts.Kind<Page>();
        facts.Kind<PageText>();
        facts.Kind<PageOwner>();
        facts.Kind<Completeness>();
        facts.Kind<Package>();
        var packages = facts.OutputFolder("packages");
        packages.Add((Package package) => package.Zip);
        Packages = packages;

        var split = facts.Rule<SplitInputs>()
            .ProducingMany<Page>()
            .Create("split", version: 1);
        split.Anchor(inputs => inputs.Scan);
        Split = split;

        var readPage = facts.Rule<ReadPageInputs>()
            .Producing<PageText>()
            .Create("read page", version: 1);
        readPage.Anchor(inputs => inputs.Page);
        ReadPage = readPage;

        var readThesis = facts.Rule<ReadThesisInputs>()
            .Producing<ThesisAuthor>()
            .Create("read thesis", version: 1);
        readThesis.Anchor(inputs => inputs.Thesis);
        ReadThesis = readThesis;

        var assignThesis = facts.Rule<AssignThesisInputs>()
            .ProducingOptional<ThesisOwner>()
            .Create("assign thesis", version: 1);
        assignThesis.Anchor(inputs => inputs.Author);
        assignThesis.LookupSet(inputs => inputs.Students)
            .InvalidatedWhenAnyOfTheseChange(student => student.Name);
        AssignThesis = assignThesis;

        var assignPages = facts.Rule<AssignPagesInputs>()
            .ProducingMany<PageOwner>()
            .Create("assign pages", version: 1);
        assignPages.Anchor(inputs => inputs.Scan)
            .InvalidatedWhenAnyOfTheseChange(scan => scan.Path);
        assignPages.LookupSet(inputs => inputs.Pages)
            .Where((inputs, page) => page.Key.Pdf == inputs.Scan.Path)
            .InvalidatedWhenAnyOfTheseChange(page => page.Key)
            .BlockedIfEmpty();
        assignPages.LookupSet(inputs => inputs.Texts)
            .Match(
                inputs => inputs.Pages,
                (page, text) => text.Page == page.Key,
                match => match.BlockedIfUnmatched());
        assignPages.LookupSet(inputs => inputs.Students);
        AssignPages = assignPages;

        var pack = facts.Rule<PackInputs>()
            .Producing<PackOutputs>()
            .Create("pack", version: 1);
        pack.Anchor(inputs => inputs.Student)
            .InvalidatedWhenAnyOfTheseChange(student => student.Name);
        pack.Lookup(inputs => inputs.ThesisOwner)
            .Where((inputs, owner) => owner.Student == inputs.Student.Id);
        pack.Lookup(inputs => inputs.Thesis)
            .Where((inputs, thesis) => thesis.Path == inputs.ThesisOwner!.Thesis);
        pack.LookupSet(inputs => inputs.Owners)
            .Where((inputs, owner) => owner.Student == inputs.Student.Id);
        pack.LookupSet(inputs => inputs.Texts)
            .Match(inputs => inputs.Owners, (owner, text) => text.Page == owner.Page)
            .InvalidatedWhenAnyOfTheseChange(text => new { text.Kind, text.Language });
        pack.LookupSet(inputs => inputs.Pages)
            .Match(inputs => inputs.Owners, (owner, page) => page.Key == owner.Page);
        Pack = pack;
    }

    internal PartitionKey<Year> Years { get; }
    internal InputFolder Scans { get; }
    internal InputFolder Theses { get; }
    internal OutputFolder Packages { get; }
    internal Rule<SplitInputs, Page[]> Split { get; }
    internal Rule<ReadPageInputs, PageText> ReadPage { get; }
    internal Rule<ReadThesisInputs, ThesisAuthor> ReadThesis { get; }
    internal Rule<AssignThesisInputs, ThesisOwner?> AssignThesis { get; }
    internal Rule<AssignPagesInputs, PageOwner[]> AssignPages { get; }
    internal Rule<PackInputs, PackOutputs> Pack { get; }
}
