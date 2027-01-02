using Microsoft.Data.Sqlite;

namespace FactsLib.Tests;

/// <summary>How an attempt ended. The values are those in the database.</summary>
public enum SavedEnding
{
    Accepted = 1,
    Failed = 2,
    Cancelled = 3,
    Rejected = 4,
    Interrupted = 5,
}

/// <summary>How a run ended. The values are those in the database.</summary>
public enum SavedRunEnding
{
    Finished = 1,
    Cancelled = 2,
    Interrupted = 3,
}

/// <summary>Why an attempt failed. The values are those in the database.</summary>
public enum SavedFailure
{
    Host = 1,
    NoResult = 2,
    SeveralFound = 3,
}

/// <summary>What the database says about an attempt.</summary>
public sealed record SavedAttempt(
    long Id,
    long Run,
    string Rule,
    SavedEnding? Ending,
    SavedFailure? Failure,
    string? Message,
    string? Details);

/// <summary>A new database with one partition, to run the rules of a test in.</summary>
internal sealed class RuleDatabase<TDeclarations> : IAsyncDisposable
{
    private readonly TempFolder _temp;
    private readonly string _path;
    private readonly PartitionKey<Year> _years;
    private readonly ulong _shuffleSeed;

    private RuleDatabase(
        TempFolder temp,
        string path,
        PartitionKey<Year> years,
        TDeclarations declarations,
        FactsEngine engine,
        Partition partition,
        ulong shuffleSeed)
    {
        _shuffleSeed = shuffleSeed;
        _temp = temp;
        _path = path;
        _years = years;
        Declarations = declarations;
        Engine = engine;
        Partition = partition;
    }

    internal TDeclarations Declarations { get; }
    internal FactsEngine Engine { get; }
    internal Partition Partition { get; }
    internal string Path => _path;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    internal static async Task<RuleDatabase<TDeclarations>> Create(
        Func<FactsBuilder, TDeclarations> declare,
        TimeSpan? busyTimeout = null,
        ulong shuffleSeed = 0)
    {
        var temp = new TempFolder();
        try
        {
            return await Open(temp, temp.PathOf("rules.db"), declare, busyTimeout, shuffleSeed);
        }
        catch
        {
            temp.Dispose();
            throw;
        }
    }

    /// <summary>Closes this database and opens its file with other declarations.</summary>
    internal async Task<RuleDatabase<TDeclarations>> Reopen(
        Func<FactsBuilder, TDeclarations> declare,
        OpenHandlers? handlers = null)
    {
        await Engine.DisposeAsync();
        return await Open(_temp, _path, declare, busyTimeout: null, _shuffleSeed, handlers);
    }

    /// <summary>
    /// Copies the database as it is now. If a run is open, the copy looks like the database after its process died,
    /// since nobody holds the lock of that run.
    /// </summary>
    internal string CopyAsAfterCrash()
    {
        var name = $"{Guid.NewGuid():N}.db";
        var path = _temp.PathOf(name);
        using var connection = new SqliteConnection($"Data Source={Path};Pooling=False");
        connection.Open();
        using var command = connection.CreateCommand();
        command.CommandText = "VACUUM INTO $path";
        command.Parameters.AddWithValue("$path", path);
        command.ExecuteNonQuery();
        return path;
    }

    /// <summary>Closes this database and opens a copy of it.</summary>
    internal async Task<RuleDatabase<TDeclarations>> OpenCopy(
        string path,
        Func<FactsBuilder, TDeclarations> declare)
    {
        await Engine.DisposeAsync();
        return await Open(_temp, path, declare, busyTimeout: null, _shuffleSeed);
    }

    private static async Task<RuleDatabase<TDeclarations>> Open(
        TempFolder temp,
        string path,
        Func<FactsBuilder, TDeclarations> declare,
        TimeSpan? busyTimeout,
        ulong shuffleSeed,
        OpenHandlers? handlers = null)
    {
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<Year>();
        var declarations = declare(facts);
        var options = new DatabaseOptions
        {
            Path = path,
            BusyTimeout = busyTimeout ?? TimeSpan.FromSeconds(30),
            ShuffleSeed = shuffleSeed,
        };
        var engine = await facts.Open(options, handlers ?? TestHandlers.Migrate, Ct);
        var partitionOptions = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        var partition = await engine.OpenPartition(years, new Year(2026), partitionOptions, Ct);
        return new RuleDatabase<TDeclarations>(temp, path, years, declarations, engine, partition, shuffleSeed);
    }

    internal async Task<Partition> OpenOtherPartition()
    {
        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        return await Engine.OpenPartition(_years, new Year(2027), options, Ct);
    }

    internal async Task Record<TFact>(params TFact[] items) where TFact : notnull
    {
        using var changes = Partition.NewChangeSet();
        changes.RecordRange(items);
        await changes.Save(Ct);
    }

    /// <summary>Goes through all listed rules once, in a run of its own.</summary>
    internal Task RunOnce(params RuleCode[] rules)
    {
        var options = new ExecuteAllOptions
        {
            Rules = rules,
        };
        return RunOnce(options);
    }

    /// <summary>Goes through the rules once, in a run of its own.</summary>
    internal async Task RunOnce(ExecuteAllOptions options)
    {
        await using var run = await Partition.StartRun(Ct);
        await run.ExecuteAll(options, Ct);
        await run.Finish(Ct);
    }

    internal async Task<List<TFact>> ReadCurrent<TFact>() where TFact : notnull
    {
        await using var facts = Partition.QueryAllCurrent<TFact>(Ct);
        return await facts
            .Select(static fact => fact.GetValue())
            .ToListAsync(Ct);
    }

    /// <summary>Reads all attempts, in the order of their ids.</summary>
    internal List<SavedAttempt> ReadAttempts()
    {
        const string sql = """
            SELECT a.attempt_id, a.run_id, r.name, a.ending, a.error_kind, a.error_message, a.error_details
            FROM facts_attempts a
            JOIN facts_rules r ON r.position = a.rule_position
            ORDER BY a.attempt_id
            """;
        return Read(sql, ReadAttempt);
    }

    private static SavedAttempt ReadAttempt(SqliteDataReader row)
    {
        long id = row.GetInt64(0);
        long run = row.GetInt64(1);
        string rule = row.GetString(2);
        SavedEnding? ending = row.IsDBNull(3) ? null : (SavedEnding) row.GetInt32(3);
        SavedFailure? failure = row.IsDBNull(4) ? null : (SavedFailure) row.GetInt32(4);
        string? message = row.IsDBNull(5) ? null : row.GetString(5);
        string? details = row.IsDBNull(6) ? null : row.GetString(6);
        return new SavedAttempt(
            Id: id,
            Run: run,
            Rule: rule,
            Ending: ending,
            Failure: failure,
            Message: message,
            Details: details);
    }

    /// <summary>How each run ended, in the order they started, or null if it is open.</summary>
    internal List<SavedRunEnding?> ReadRuns()
    {
        return Read("SELECT ending, ended_at IS NOT NULL FROM facts_runs ORDER BY run_id", ReadRun);
    }

    private static SavedRunEnding? ReadRun(SqliteDataReader row)
    {
        SavedRunEnding? ending = row.IsDBNull(0) ? null : (SavedRunEnding) row.GetInt32(0);
        var isTimeKnown = ending is SavedRunEnding.Finished or SavedRunEnding.Cancelled;
        Assert.Equal(expected: isTimeKnown, actual: row.GetBoolean(1));
        return ending;
    }

    internal List<T> Read<T>(string sql, Func<SqliteDataReader, T> read)
    {
        using var connection = new SqliteConnection($"Data Source={Path};Mode=ReadOnly;Pooling=False");
        connection.Open();
        using var command = connection.CreateCommand();
        command.CommandText = sql;
        using var reader = command.ExecuteReader();
        var rows = new List<T>();
        while (reader.Read())
        {
            rows.Add(read(reader));
        }
        return rows;
    }

    public async ValueTask DisposeAsync()
    {
        await Engine.DisposeAsync();
        _temp.Dispose();
    }
}
