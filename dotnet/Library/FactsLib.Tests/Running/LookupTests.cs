namespace FactsLib.Tests;

[FactKind]
public sealed record Student([FactKey] int Id, string Name, string? Supervisor);

[FactKind]
public sealed record Supervisor([FactKey] string Name, string Email);

[FactKind]
public sealed record Submission([FactKey] int Id, int Student, DateTimeOffset SubmittedAt, FactFile Thesis);

[FactKind]
public sealed record Package([FactKey] int Student, int Submission, string? Email);

public sealed record PackageInputs(Student Student, Submission Submission, Supervisor? Supervisor);

public sealed record ChainInputs(Student Student, Supervisor? Supervisor, Student Colleague);

/// <summary>Chapter 6 of the guide.</summary>
public sealed class LookupTests
{
    private static readonly Student Ion = new(1234, "Ion", Supervisor: "Popa Ana");

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static Task<RuleDatabase<Rule<PackageInputs, Package>>> CreateDatabase()
    {
        return CreateDatabase(
            static package =>
            {
                package.Lookup(i => i.Submission)
                    .Where((i, s) => s.Student == i.Student.Id)
                    .PickMaxBy(s => s.SubmittedAt);
                package.Lookup(i => i.Supervisor)
                    .Where((i, s) => s.Name == i.Student.Supervisor);
            });
    }

    private static Task<RuleDatabase<Rule<PackageInputs, Package>>> CreateDatabase(
        Action<RuleBuilder<PackageInputs, Package>> declareLookups)
    {
        return RuleDatabase<Rule<PackageInputs, Package>>.Create(
            facts =>
            {
                facts.InputFolder(SampleFile.Folder.Name);
                facts.Kind<Student>();
                facts.Kind<Supervisor>();
                facts.Kind<Submission>();
                facts.Kind<Package>();
                var package = facts.Rule<PackageInputs>()
                    .Producing<Package>()
                    .Create("package", version: 1);
                package.Anchor(i => i.Student);
                declareLookups(package);
                return package;
            });
    }

    private static Submission NewSubmission(int id, int day, int student = 1234)
    {
        var at = new DateTimeOffset(year: 2026, month: 5, day: day, hour: 0, minute: 0, second: 0, TimeSpan.Zero);
        var content = BitConverter.GetBytes(id);
        var hash = Hash.Of(content);
        var file = SampleFile.New(SampleFile.Folder, $"{id}.pdf", content.Length, at, hash);
        return new Submission(id, student, at, file);
    }

    /// <summary>Runs the rule and returns the packages that it made.</summary>
    private static async Task<List<Package>> Run(RuleDatabase<Rule<PackageInputs, Package>> database)
    {
        var made = new List<Package>();
        await database.RunOnce(database.Declarations.RunWith(
            (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var package = new Package(
                        job.Inputs.Student.Id,
                        Submission: job.Inputs.Submission.Id,
                        Email: job.Inputs.Supervisor?.Email.GetValue());
                    made.Add(package);
                    job.Complete(package);
                }
                return Task.CompletedTask;
            },
            chunkSize: 10));
        return made;
    }

    [Fact]
    public async Task AJobIsStaleWhenItsSearchGivesAnotherAnswer()
    {
        await using var database = await CreateDatabase();
        await database.Record(Ion);
        // It waits for a submission.
        Assert.Empty(await Run(database));
        Assert.Empty(database.ReadAttempts());

        await database.Record(NewSubmission(id: 7, day: 3));
        Assert.Equal(expected: [new Package(1234, Submission: 7, Email: null)], actual: await Run(database));
        var older = NewSubmission(id: 6, day: 1);
        var ofAnother = NewSubmission(id: 5, day: 9, student: 1);
        await database.Record(older, ofAnother);
        Assert.Empty(await Run(database));
        await database.Record(NewSubmission(id: 8, day: 9));
        Assert.Equal(expected: [new Package(1234, Submission: 8, Email: null)], actual: await Run(database));
        await database.Record(new Supervisor("Popa Ana", "ana@example.com"));
        Assert.Equal(
            expected: [new Package(1234, Submission: 8, Email: "ana@example.com")],
            actual: await Run(database));
        Assert.Empty(await Run(database));
    }

    [Fact]
    public async Task SeveralMatchesFailTheJobWithoutCallingItsCode()
    {
        await using var database = await CreateDatabase(
            static package =>
            {
                package.Lookup(i => i.Submission)
                    .Where((i, s) => s.Student == i.Student.Id);
                package.Lookup(i => i.Supervisor);
            });
        await database.Record(Ion);
        var first = NewSubmission(id: 7, day: 3);
        var second = NewSubmission(id: 8, day: 9);
        await database.Record(first, second);
        Assert.Empty(await Run(database));

        var attempt = Assert.Single(database.ReadAttempts());
        Assert.Equal(expected: SavedFailure.SeveralFound, actual: attempt.Failure);
    }

    [Fact]
    public async Task PicksDecideInOrder()
    {
        await using var database = await CreateDatabase(
            static package =>
            {
                package.Lookup(i => i.Submission)
                    .PickBy(s => s.SubmittedAt, PickOrder.Min)
                    .ThenMaxBy(s => s.Student)
                    .ThenMinBy(s => s.Id);
                package.Lookup(i => i.Supervisor);
            });
        await database.Record(Ion);
        var later = NewSubmission(id: 1, day: 2, student: 9);
        var ofLesserStudent = NewSubmission(id: 2, day: 1, student: 1);
        var ofGreaterId = NewSubmission(id: 4, day: 1, student: 2);
        var picked = NewSubmission(id: 3, day: 1, student: 2);
        await database.Record(later, ofLesserStudent, ofGreaterId, picked);
        var package = Assert.Single(await Run(database));
        Assert.Equal(expected: 3, actual: package.Submission);
    }

    [Fact]
    public async Task AnOptionalInputCanBeRequiredByARule()
    {
        await using var database = await CreateDatabase(
            static package =>
            {
                package.Lookup(i => i.Submission);
                package.Lookup(i => i.Supervisor)
                    .Where((i, s) => s.Name == i.Student.Supervisor)
                    .BlockedIfMissing();
            });
        await database.Record(Ion);
        await database.Record(NewSubmission(id: 7, day: 3));
        Assert.Empty(await Run(database));
        await database.Record(new Supervisor("Popa Ana", "ana@example.com"));
        Assert.Single(await Run(database));
    }

    [Fact]
    public async Task AnInputIsReadByItsId()
    {
        InputId<PackageInputs, Submission> submission = default;
        InputId<PackageInputs, Supervisor> supervisor = default;
        await using var database = await CreateDatabase(
            package =>
            {
                submission = package.Lookup(i => i.Submission);
                supervisor = package.Lookup(i => i.Supervisor);
            });
        await database.Record(Ion);
        await database.Record(NewSubmission(id: 7, day: 3));
        await using var run = await database.Partition.StartRun(Ct);
        await using var frontier = await run.Frontier(database.Declarations, Ct);
        await using var chunk = await frontier.Claim(maxJobs: 1, Ct);
        Assert.NotNull(chunk);
        var job = Assert.Single(chunk.Jobs);

        var input = job.GetInput(submission);
        Assert.Equal(expected: 7, actual: input.Id);
        var isFound = job.TryGetInput(submission, out var found);
        Assert.True(isFound);
        Assert.Equal(expected: 7, actual: found.Id);
        var isSupervisorFound = job.TryGetInput(supervisor, out _);
        Assert.False(isSupervisorFound);
        var error = Assert.Throws<InvalidOperationException>(() => job.GetInput(supervisor));
        Assert.Contains("'Supervisor'", error.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task ARequiredLookupCannotSearchWithAnOptionalOne()
    {
        using var temp = new TempFolder();
        var path = temp.PathOf("facts.db");
        var facts = new FactsBuilder();
        facts.PartitionKey<Year>();
        facts.Kind<Student>();
        facts.Kind<Supervisor>();
        facts.Kind<Package>();
        var rule = facts.Rule<ChainInputs>()
            .Producing<Package>()
            .Create("chain", version: 1);
        rule.Anchor(i => i.Student);
        rule.Lookup(i => i.Supervisor);
        rule.Lookup(i => i.Colleague)
            .Where((i, s) => s.Supervisor == i.Supervisor!.Name);

        var error = await Assert.ThrowsAsync<ArgumentException>(() => facts.Open($"Data Source={path}", TestHandlers.Migrate, Ct));
        Assert.Contains("'Colleague'", error.Message, StringComparison.Ordinal);
        Assert.Contains("'Supervisor'", error.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task DuplicatesAndPicksOutOfOrderAreRefused()
    {
        await AssertRefused(static package => package.Anchor(i => i.Submission), reason: "anchor");
        await AssertRefused(static package => package.Lookup(i => i.Student), reason: "already declared");
        await AssertRefused(
            static package =>
            {
                package.Lookup(i => i.Submission)
                    .ThenMinBy(s => s.Id);
            },
            reason: "pick");
        await AssertRefused(
            static package =>
            {
                package.Lookup(i => i.Submission)
                    .PickMaxBy(s => s.Id)
                    .PickMinBy(s => s.Student);
            },
            reason: "pick");
        await AssertRefused(
            static package =>
            {
                package.Lookup(i => i.Submission)
                    .PickBy(s => s.Id, (PickOrder) 9);
            },
            reason: "order");
        await AssertRefused(
            static package =>
            {
                package.Lookup(i => i.Submission);
                package.Lookup(i => i.Supervisor)
                    .PickMaxBy(s => s.Email);
            },
            reason: "Email");
    }

    private static async Task AssertRefused(
        Action<RuleBuilder<PackageInputs, Package>> declare,
        string reason)
    {
        var error = await Assert.ThrowsAnyAsync<Exception>(Create);
        Assert.Contains(expectedSubstring: reason, actualString: error.Message, StringComparison.Ordinal);

        Task Create()
        {
            return CreateDatabase(declare);
        }
    }
}
