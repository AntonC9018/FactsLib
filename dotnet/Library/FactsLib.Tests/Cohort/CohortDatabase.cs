using System.Text.Json;
using Microsoft.Data.Sqlite;

namespace FactsLib.Tests.Cohort;

/// <summary>The files of the mock cohort in folders, and a database that is kept up to date with them.</summary>
internal sealed class CohortDatabase : IAsyncDisposable
{
    private readonly TempFolder _temp = new();
    private string _databaseName;
    private DateTime _nextTime = new(year: 2026, month: 6, day: 1, hour: 0, minute: 0, second: 0, DateTimeKind.Utc);

    private CohortDatabase(MockCohort cohort, string databaseName)
    {
        _databaseName = databaseName;
        Cohort = cohort;
        // Year theses need no documents.
        Students =
        [
            .. cohort.Theses
                .Where(static thesis => thesis.Type != ThesisType.An && thesis.Student is not null)
                .Select(static (thesis, i) => new Student(i + 1, thesis.Student!, thesis.TitleRo, thesis.TitleRu)),
        ];
    }

    internal MockCohort Cohort { get; }

    /// <summary>The list that is recorded before each run.</summary>
    internal List<Student> Students { get; }

    internal CohortRules Rules { get; private set; } = null!;
    internal CohortJobs Jobs { get; private set; } = null!;
    internal FactsEngine Engine { get; private set; } = null!;
    internal Partition Year { get; private set; } = null!;
    internal string PackagesPath => _temp.PathOf("packages");

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    internal static async Task<CohortDatabase> Create()
    {
        var database = new CohortDatabase(MockCohort.Read(), "cohort.db");
        Directory.CreateDirectory(database._temp.PathOf("scans"));
        Directory.CreateDirectory(database._temp.PathOf("theses"));
        foreach (var scan in database.Cohort.Scans)
        {
            database.WriteScan(scan.File, scan.Pages);
        }
        foreach (var thesis in database.Cohort.ThesisPdfs)
        {
            database.WriteThesis(thesis);
        }
        await database.Open(database._databaseName);
        return database;
    }

    private async Task Open(string name)
    {
        var facts = new FactsBuilder();
        Rules = new CohortRules(facts);
        Jobs = new CohortJobs(Rules);
        var options = new DatabaseOptions
        {
            Path = _temp.PathOf(name),
            ShuffleSeed = 1,
        };
        Engine = await facts.Open(options, TestHandlers.None, Ct);
        var partition = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
            InputFolders =
            {
                [Rules.Scans] = _temp.PathOf("scans"),
                [Rules.Theses] = _temp.PathOf("theses"),
            },
            OutputFolders =
            {
                [Rules.Packages] = PackagesPath,
            },
        };
        Year = await Engine.OpenPartition(Rules.Years, new Year(2026), partition, Ct);
    }

    internal PageEntry[] PagesOf(string scan) => Cohort.Scans.Single(entry => entry.File == scan).Pages;

    internal int StudentOf(string name) => Students.Single(student => student.Name == name).Id;

    internal void WriteScan(string name, PageEntry[] pages) => WriteJson($"scans/{name}", pages);

    internal void WriteThesis(ThesisPdfEntry thesis) => WriteJson($"theses/{thesis.File}", thesis);

    private void WriteJson<T>(string relativePath, T content)
    {
        var json = JsonSerializer.SerializeToUtf8Bytes(content, MockCohort.JsonOptions);
        WriteInput(relativePath, json);
    }

    /// <summary>Gives each file another time, so that the engine does not have to hash all of them each time.</summary>
    internal void WriteInput(string relativePath, byte[] content)
    {
        var path = _temp.PathOf(relativePath);
        File.WriteAllBytes(path, content);
        File.SetLastWriteTimeUtc(path, _nextTime);
        _nextTime = _nextTime.AddMinutes(1);
    }

    internal void DeleteInput(string relativePath) => File.Delete(_temp.PathOf(relativePath));

    /// <summary>Records the list and the files that are in the folders now.</summary>
    internal async Task Import()
    {
        var scans = new List<Scan>();
        foreach (var name in ListFiles("scans"))
        {
            scans.Add(new Scan(name, await Year.InputFile(Rules.Scans, name, Ct)));
        }
        var theses = new List<ThesisPdf>();
        foreach (var name in ListFiles("theses"))
        {
            theses.Add(new ThesisPdf(name, await Year.InputFile(Rules.Theses, name, Ct)));
        }
        using var changes = Year.NewChangeSet();
        changes.Rescan(Students);
        changes.Rescan(scans);
        changes.Rescan(theses);
        await changes.Save(Ct);
    }

    private IEnumerable<string> ListFiles(string folder)
    {
        return Directory.EnumerateFiles(_temp.PathOf(folder))
            .Select(static path => Path.GetFileName(path));
    }

    internal async Task Run()
    {
        await using var run = await Year.StartRun(Ct);
        await run.ExecuteAll(
            new ExecuteAllOptions
            {
                Rules = Jobs.Code,
            },
            Ct);
        await run.Finish(Ct);
    }

    /// <summary>Imports, runs, and returns the names of the jobs that ran.</summary>
    internal async Task<string[]> Update()
    {
        await Import();
        await Run();
        return Jobs.TakeStarted();
    }

    internal async Task<string[]> Publish()
    {
        using var result = await Year.Publish(Rules.Packages, new PublishOptions(), Ct);
        return [.. result.Files.Select(static file => file.ToString())];
    }

    internal async Task<List<TFact>> ReadCurrent<TFact>() where TFact : notnull
    {
        await using var facts = Year.QueryAllCurrent<TFact>(Ct);
        return await facts
            .Select(static fact => fact.GetValue())
            .ToListAsync(Ct);
    }

    internal async Task<string> MissingFor(string student)
    {
        var id = StudentOf(student);
        var all = await ReadCurrent<Completeness>();
        return all.Single(completeness => completeness.Student == id).Missing;
    }

    /// <summary>Everything the pipeline made, as text. File times and ids of the engine are left out.</summary>
    internal async Task<string[]> Snapshot()
    {
        var owners = await ReadCurrent<PageOwner>();
        var theses = await ReadCurrent<ThesisOwner>();
        var completeness = await ReadCurrent<Completeness>();
        var packages = await ReadCurrent<Package>();
        IEnumerable<string> lines =
        [
            .. owners.Select(static owner => $"{owner}"),
            .. theses.Select(static owner => $"{owner}"),
            .. completeness.Select(static it => $"{it}"),
            .. packages.Select(static package => $"{package.Student} {package.Zip.Path} {package.Zip.Hash}"),
        ];
        return [.. lines.Order(StringComparer.Ordinal)];
    }

    /// <summary>Checks that the results are the same as if everything was made from the current files at once.</summary>
    internal async Task AssertSameAsRebuilt()
    {
        var actual = await Snapshot();
        var (engine, year, rules, jobs) = (Engine, Year, Rules, Jobs);
        var name = $"{Guid.NewGuid():N}.db";
        await Open(name);
        try
        {
            await Update();
            Assert.Equal(expected: await Snapshot(), actual: actual);
        }
        finally
        {
            await Engine.DisposeAsync();
            (Engine, Year, Rules, Jobs) = (engine, year, rules, jobs);
        }
    }

    /// <summary>Copies the database and its files as they would be if the process died now.</summary>
    internal string CopyAsAfterCrash()
    {
        var copyName = $"{Guid.NewGuid():N}.db";
        using var connection = new SqliteConnection($"Data Source={_temp.PathOf(_databaseName)};Pooling=False");
        connection.Open();
        using var command = connection.CreateCommand();
        command.CommandText = "VACUUM INTO $path";
        command.Parameters.AddWithValue("$path", _temp.PathOf(copyName));
        command.ExecuteNonQuery();
        var files = _temp.PathOf($"{_databaseName}.facts");
        var copy = _temp.PathOf($"{copyName}.facts");
        Directory.CreateDirectory(copy);
        foreach (var path in Directory.EnumerateFiles(path: files, searchPattern: "*", SearchOption.AllDirectories))
        {
            var name = Path.GetRelativePath(relativeTo: files, path: path);
            // The system frees the lock of a run when its process dies.
            if (name.StartsWith("locks", StringComparison.Ordinal))
            {
                continue;
            }
            var target = Path.Combine(path1: copy, path2: name);
            var folder = Path.GetDirectoryName(target)!;
            Directory.CreateDirectory(folder);
            File.Copy(sourceFileName: path, destFileName: target);
        }
        return copyName;
    }

    /// <summary>Closes the database, and continues with a copy.</summary>
    internal async Task ContinueWith(string copy)
    {
        await Engine.DisposeAsync();
        _databaseName = copy;
        await Open(copy);
    }

    public async ValueTask DisposeAsync()
    {
        await Engine.DisposeAsync();
        _temp.Dispose();
    }
}
