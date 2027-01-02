using System.IO.Compression;
using System.Text.Json;

namespace FactsLib.Tests.Cohort;

public sealed class CohortTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static async Task<CohortDatabase> CreateFinished()
    {
        var database = await CohortDatabase.Create();
        await database.Update();
        return database;
    }

    [Fact]
    public async Task EachStudentGetsTheExpectedResult()
    {
        await using var database = await CreateFinished();
        var cohort = database.Cohort;

        var names = database.Students.ToDictionary(
            keySelector: static student => student.Id,
            elementSelector: static student => student.Name);
        var owners = await database.ReadCurrent<PageOwner>();
        var actualOwners = owners.ToDictionary(
            keySelector: static owner => owner.Page,
            elementSelector: owner => names[owner.Student]);
        var expectedOwners = new Dictionary<PageKey, string>();
        foreach (var scan in cohort.Scans)
        {
            foreach (var page in scan.Pages.Where(static page => page.Owner is not null))
            {
                expectedOwners.Add(new PageKey(scan.File, page.Number), page.Owner!);
            }
        }
        Assert.Equal(expected: expectedOwners, actual: actualOwners);

        var completeness = await database.ReadCurrent<Completeness>();
        var actualMissing = completeness.ToDictionary(
            keySelector: it => names[it.Student],
            elementSelector: static it => it.Missing);
        var expectedMissing = cohort.Expected.ToDictionary(
            keySelector: static it => it.Student,
            elementSelector: MissingOf);
        Assert.Equal(expected: expectedMissing, actual: actualMissing);

        var published = await database.Publish();
        var complete = cohort.Expected.Where(static it => it.Missing is [])
            .ToArray();
        var expectedFiles = complete
            .Select(static it => $"Added: {it.Student}.zip")
            .Order(StringComparer.Ordinal);
        Assert.Equal(expected: expectedFiles, actual: published.Order(StringComparer.Ordinal));
        foreach (var expected in complete)
        {
            var expectedPages = PagesOf(expected);
            var actualPages = ReadZip(database, expected.Student);
            Assert.Equal(expected: expectedPages, actual: actualPages);
        }
    }

    private static string MissingOf(ExpectedPackage expected)
    {
        var names = expected.Missing.Select(static name => name switch
        {
            "thesisPdf" => CohortJobs.ThesisName,
            "titlePageRo" => nameof(PageKind.TitlePage),
            "aviz" => nameof(PageKind.Aviz),
            "formular" => nameof(PageKind.Formular),
            "declaration" => nameof(PageKind.Declaration),
            _ => throw new ArgumentOutOfRangeException(nameof(expected), name, message: null),
        });
        return string.Join(", ", names);
    }

    /// <summary>Returns the number that the later page of each form has in its scan.</summary>
    private static Dictionary<string, int> PagesOf(ExpectedPackage expected)
    {
        var pages = new Dictionary<string, PageReference[]>
        {
            [nameof(expected.Aviz)] = expected.Aviz,
            [nameof(expected.Declaration)] = expected.Declaration,
            [nameof(expected.Formular)] = expected.Formular,
            [nameof(PageKind.TitlePage)] = expected.TitlePageRo,
            [nameof(expected.TitlePageRu)] = expected.TitlePageRu,
        };
        return pages
            .Where(static form => form.Value is not [])
            .ToDictionary(
                keySelector: static form => form.Key,
                elementSelector: static form => form.Value[^1].Number);
    }

    /// <summary>Returns the number that each scanned page in the ZIP had in its scan.</summary>
    private static Dictionary<string, int> ReadZip(CohortDatabase database, string student)
    {
        var path = Path.Combine(database.PackagesPath, $"{student}.zip");
        using var zip = ZipFile.OpenRead(path);
        var pages = new Dictionary<string, int>();
        foreach (var entry in zip.Entries.Where(static entry => entry.Name != CohortJobs.ThesisName))
        {
            using var content = entry.Open();
            var page = JsonSerializer.Deserialize<PageEntry>(content, MockCohort.JsonOptions)!;
            pages.Add(entry.Name, page.Number);
        }
        return pages;
    }

    [Fact]
    public async Task NothingRunsWithoutAChange()
    {
        await using var database = await CreateFinished();

        Assert.Empty(await database.Update());
    }

    [Fact]
    public async Task ABetterScanOfOnePageRepeatsNoOtherOcr()
    {
        await using var database = await CreateFinished();
        var pages = database.PagesOf("scan_015.pdf");
        pages[1] = pages[1] with
        {
            IsNoisy = false,
        };
        database.WriteScan("scan_015.pdf", pages);

        // The text is the same, so the page still belongs to the same student. The image is another one.
        string[] expected =
        [
            "pack Veverițeanu Ion",
            "read scan_015.pdf 2",
            "split scan_015.pdf",
        ];
        Assert.Equal(expected: expected, actual: await database.Update());
        await database.AssertSameAsRebuilt();
    }

    [Fact]
    public async Task AThesisThatArrivesLaterCompletesThePackage()
    {
        await using var database = await CreateFinished();
        const string student = "Umbreluță Nicolae";
        Assert.Equal(expected: "Thesis", actual: await database.MissingFor(student));

        database.WriteThesis(new ThesisPdfEntry("teza_016.pdf", TitlePageNames: [student], Owner: student));

        string[] expected =
        [
            "assign teza_016.pdf",
            $"pack {student}",
            "read teza_016.pdf",
        ];
        Assert.Equal(expected: expected, actual: await database.Update());
        Assert.Empty(await database.MissingFor(student));
        await database.AssertSameAsRebuilt();
    }

    [Fact]
    public async Task OnlyWhatOneScanAffectsIsUpdated()
    {
        await using var database = await CreateFinished();
        const string student = "Umbreluță Nicolae";
        database.WriteThesis(new ThesisPdfEntry("teza_016.pdf", TitlePageNames: [student], Owner: student));
        var pages = database.PagesOf("scan_015.pdf");
        pages[1] = pages[1] with
        {
            IsNoisy = false,
        };
        database.WriteScan("scan_015.pdf", pages);
        await database.Import();

        var closure = Closure.Downstream(Scan.NewKey("scan_015.pdf"));
        await database.Run(closure);
        string[] ofScan =
        [
            "pack Veverițeanu Ion",
            "read scan_015.pdf 2",
            "split scan_015.pdf",
        ];
        Assert.Equal(expected: ofScan, actual: database.Jobs.TakeStarted());

        string[] ofThesis =
        [
            "assign teza_016.pdf",
            $"pack {student}",
            "read teza_016.pdf",
        ];
        Assert.Equal(expected: ofThesis, actual: await database.Update());
        await database.AssertSameAsRebuilt();
    }

    [Fact]
    public async Task AThesisOfAnotherStudentMoves()
    {
        await using var database = await CreateFinished();
        const string before = "Trifoiescu Maria";
        const string after = "Umbreluță Nicolae";
        var thesis = database.Cohort.ThesisPdfs.Single(static thesis => thesis.Owner == before);

        database.WriteThesis(thesis with
        {
            TitlePageNames = [after],
        });

        string[] expected =
        [
            $"assign {thesis.File}",
            $"pack {before}",
            $"pack {after}",
            $"read {thesis.File}",
        ];
        Assert.Equal(expected: expected, actual: await database.Update());
        Assert.Equal(expected: "Thesis", actual: await database.MissingFor(before));
        Assert.Empty(await database.MissingFor(after));
        await database.AssertSameAsRebuilt();
    }

    [Fact]
    public async Task ACorrectedNameRepeatsNoOcr()
    {
        await using var database = await CreateFinished();
        var index = database.Students.FindIndex(static student => student.Name == "Trifoiescu Maria");
        database.Students[index] = database.Students[index] with
        {
            Name = "Trifoiescu Maria-Ana",
        };

        var started = await database.Update();

        Assert.DoesNotContain(started, static job => job.StartsWith("read", StringComparison.Ordinal));
        Assert.Equal(
            expected: ["pack Trifoiescu Maria-Ana"],
            actual: started.Where(static job => job.StartsWith("pack", StringComparison.Ordinal)));
        await database.AssertSameAsRebuilt();
    }

    [Fact]
    public async Task ThePagesOfADeletedScanAreMissingAgain()
    {
        await using var database = await CreateFinished();
        await database.Publish();
        database.DeleteInput("scans/scan_009.pdf");

        Assert.Equal(expected: ["pack Trifoiescu Maria"], actual: await database.Update());

        Assert.Equal(
            expected: "TitlePage, Aviz, Formular, Declaration",
            actual: await database.MissingFor("Trifoiescu Maria"));
        Assert.Contains("Deleted: Trifoiescu Maria.zip", await database.Publish());
        await database.AssertSameAsRebuilt();
    }

    [Fact]
    public async Task TheUserCanPickTheOwnerOfAPage()
    {
        await using var database = await CreateFinished();
        const string student = "Ariciuc Ion-Vasile";
        Assert.Equal(expected: "Declaration", actual: await database.MissingFor(student));
        var page = new PageKey("scan_001.pdf", Number: 1);

        using (var changes = database.Year.NewChangeSet())
        {
            var owner = new PageOwner(page, database.StudentOf(student));
            changes.AddManualEntry(owner);
            await changes.Save(Ct);
        }

        Assert.Equal(expected: [$"pack {student}"], actual: await database.Update());
        Assert.Empty(await database.MissingFor(student));

        // A new scan of the page does not undo it.
        var pages = database.PagesOf(page.Pdf);
        pages[0] = pages[0] with
        {
            IsNoisy = true,
        };
        database.WriteScan(page.Pdf, pages);
        await database.Update();
        Assert.Empty(await database.MissingFor(student));

        using (var changes = database.Year.NewChangeSet())
        {
            changes.WithdrawManualEntry(PageOwner.NewKey(page));
            await changes.Save(Ct);
        }
        await database.Update();
        Assert.Equal(expected: "Declaration", actual: await database.MissingFor(student));
    }

    [Fact]
    public async Task TwoThesesOfOneStudentAreAConflictOnlyForThatStudent()
    {
        await using var database = await CreateFinished();
        var student = database.Cohort.ThesisPdfs[0].Owner;
        var before = await database.Snapshot();

        database.WriteThesis(new ThesisPdfEntry("teza_016.pdf", TitlePageNames: [student], Owner: student));

        // The engine does not know which one to take, so the job fails before its code runs. Its last result stays.
        string[] expected =
        [
            "assign teza_016.pdf",
            "read teza_016.pdf",
        ];
        Assert.Equal(expected: expected, actual: await database.Update());
        var id = database.StudentOf(student);
        var added = new ThesisOwner("teza_016.pdf", id);
        var after = await database.Snapshot();
        Assert.Equal(expected: [$"{added}"], actual: after.Except(before));

        // The last attempt failed, so the job runs again.
        database.DeleteInput("theses/teza_016.pdf");
        Assert.Equal(expected: [$"pack {student}"], actual: await database.Update());
        Assert.Equal(expected: before, actual: await database.Snapshot());
    }

    [Fact]
    public async Task AnUnreadableScanStopsOnlyItsOwnPages()
    {
        await using var database = await CohortDatabase.Create();
        var pages = database.PagesOf("scan_009.pdf");
        database.WriteInput("scans/scan_009.pdf", "%PDF"u8.ToArray());

        await database.Update();

        Assert.Equal(
            expected: "TitlePage, Aviz, Formular, Declaration",
            actual: await database.MissingFor("Trifoiescu Maria"));
        Assert.Empty(await database.MissingFor("Morcovescu Mihail"));

        database.WriteScan("scan_009.pdf", pages);
        string[] expected =
        [
            "assign scan_009.pdf",
            "pack Trifoiescu Maria",
            "read scan_009.pdf 1",
            "read scan_009.pdf 2",
            "read scan_009.pdf 3",
            "read scan_009.pdf 4",
            "split scan_009.pdf",
        ];
        Assert.Equal(expected: expected, actual: await database.Update());
        await database.AssertSameAsRebuilt();
    }

    /// <summary>The process dies as soon as one of these jobs starts.</summary>
    [Theory]
    [InlineData("split scan_009.pdf")]
    [InlineData("read scan_015.pdf 4")]
    [InlineData("assign scan_005.pdf")]
    [InlineData("pack Bostăneanu Pavel")]
    public async Task ARunContinuesAfterACrash(string deadlyJob)
    {
        await using var database = await CohortDatabase.Create();
        await database.Import();
        string? copy = null;
        var startedBefore = new List<string>();
        var copying = new Lock();
        database.Jobs.OnStarted = name =>
        {
            lock (copying)
            {
                if (copy is null)
                {
                    startedBefore.Add(name);
                }
                if (name == deadlyJob)
                {
                    copy = database.CopyAsAfterCrash();
                }
            }
        };
        await database.Run();
        Assert.NotNull(copy);

        await database.ContinueWith(copy);
        var startedAfter = await database.Update();

        // Only the chunk that was running is repeated.
        var repeated = startedBefore.Intersect(startedAfter)
            .ToArray();
        Assert.Contains(expected: deadlyJob, collection: repeated);
        Assert.InRange(actual: repeated.Length, low: 1, high: 10);
        await database.AssertSameAsRebuilt();
        Assert.Empty(await database.Update());
    }
}
