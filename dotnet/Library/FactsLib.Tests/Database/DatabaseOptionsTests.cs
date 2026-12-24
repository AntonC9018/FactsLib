using Microsoft.Data.Sqlite;

namespace FactsLib.Tests;

public sealed class DatabaseOptionsTests : IDisposable
{
    private readonly TempFolder _temp = new();

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private string DatabasePath => _temp.PathOf("options.db");

    public void Dispose() => _temp.Dispose();

    [Fact]
    public async Task OnlyThePathIsNeeded()
    {
        var options = new DatabaseOptions
        {
            Path = DatabasePath,
        };
        Assert.Equal(expected: DatabaseMode.OpenOrCreate, actual: options.Mode);
        Assert.Equal(expected: TimeSpan.FromSeconds(30), actual: options.BusyTimeout);
        Assert.Null(options.Vfs);
        Assert.Null(options.Password);
        Assert.Equal(expected: 0ul, actual: options.ShuffleSeed);

        await using (var engine = await NewFacts()
                         .Open(options, Ct))
        {
            Assert.True(engine.NeedsMigration);
            await engine.Migrate(Ct);
        }
        var existing = options with
        {
            Mode = DatabaseMode.OpenExisting,
        };
        await using var reopened = await NewFacts()
            .Open(existing, Ct);
        Assert.False(reopened.NeedsMigration);
    }

    [Fact]
    public async Task InvalidValuesAreRefusedWithoutCreatingTheDatabase()
    {
        var options = new DatabaseOptions
        {
            Path = DatabasePath,
        };
        var longest = TimeSpan.FromMilliseconds(int.MaxValue);

        await AssertRefused<ArgumentException>(default);
        await AssertRefused<ArgumentException>(options with
        {
            Path = null!,
        });
        await AssertRefused<ArgumentException>(options with
        {
            Path = string.Empty,
        });
        await AssertRefused<ArgumentException>(options with
        {
            Path = "bad\0path.db",
        });
        await AssertRefused<ArgumentException>(options with
        {
            Vfs = "mem\0db",
        });
        await AssertRefused<InvalidTextException>(options with
        {
            Vfs = "\uD800",
        });
        await AssertRefused<ArgumentOutOfRangeException>(options with
        {
            Mode = (DatabaseMode) 2,
        });
        await AssertRefused<ArgumentOutOfRangeException>(options with
        {
            BusyTimeout = TimeSpan.FromTicks(-1),
        });
        await AssertRefused<ArgumentOutOfRangeException>(options with
        {
            BusyTimeout = Timeout.InfiniteTimeSpan,
        });
        await AssertRefused<ArgumentOutOfRangeException>(options with
        {
            BusyTimeout = longest + TimeSpan.FromTicks(1),
        });
        await AssertRefused<DatabaseException>(options with
        {
            Mode = DatabaseMode.OpenExisting,
        });

        var withPassword = options with
        {
            Password = "secret",
        };
        Assert.DoesNotContain(expectedSubstring: "secret", actualString: withPassword.ToString());
        var error = await AssertRefused<ArgumentException>(withPassword);
        Assert.DoesNotContain(expectedSubstring: "secret", actualString: error.ToString());
    }

    [Theory]
    [InlineData(0, 0u)]
    [InlineData(1, 1u)]
    [InlineData(TimeSpan.TicksPerMillisecond - 1, 1u)]
    [InlineData(TimeSpan.TicksPerMillisecond, 1u)]
    [InlineData(TimeSpan.TicksPerMillisecond + 1, 2u)]
    [InlineData((int.MaxValue * TimeSpan.TicksPerMillisecond) - 1, (uint) int.MaxValue)]
    [InlineData(int.MaxValue * TimeSpan.TicksPerMillisecond, (uint) int.MaxValue)]
    public void BusyTimeoutRoundsUpToWholeMilliseconds(long ticks, uint expectedMs)
    {
        var options = new DatabaseOptions
        {
            Path = DatabasePath,
            BusyTimeout = TimeSpan.FromTicks(ticks),
        };
        Assert.Equal(expected: expectedMs, actual: options.BusyTimeoutMs);
    }

    [Theory]
    [InlineData(0)]
    [InlineData(1)]
    [InlineData(int.MaxValue * TimeSpan.TicksPerMillisecond)]
    public async Task EveryBusyTimeoutUpToTheLongestWorks(long ticks)
    {
        var options = new DatabaseOptions
        {
            Path = DatabasePath,
            BusyTimeout = TimeSpan.FromTicks(ticks),
        };
        await using var engine = await NewFacts()
            .Open(options, Ct);
        await engine.Migrate(Ct);
    }

    [Fact]
    public async Task EmptyVfsUsesDefault()
    {
        var options = new DatabaseOptions
        {
            Path = DatabasePath,
            Vfs = string.Empty,
        };
        await using var engine = await NewFacts()
            .Open(options, Ct);
        await engine.Migrate(Ct);
        Assert.True(File.Exists(DatabasePath));
    }

    [Fact]
    public async Task TheVfsIsUsedFromTheHostsSqlite()
    {
        // With `memdb`, a name starting with `/` is shared across connections of the same SQLite.
        var optionsPath = _temp.PathOf("options-memdb.db");
        var stringPath = _temp.PathOf("string-memdb.db");
        var sharedOptionsName = $"/factslib-vfs-options-{Guid.NewGuid():N}";
        var sharedStringName = $"/factslib-vfs-string-{Guid.NewGuid():N}";

        await using var fromOptions = await NewFacts()
            .Open(new DatabaseOptions
            {
                Path = sharedOptionsName,
                Vfs = "memdb",
            }, Ct);
        Assert.True(fromOptions.NeedsMigration);
        await fromOptions.Migrate(Ct);
        Assert.Equal(expected: 1L, actual: CountFactsMetaInHostMemdb(sharedOptionsName));

        await using var fromString = await NewFacts()
            .Open($"Data Source={sharedStringName};Vfs=memdb", Ct);
        Assert.True(fromString.NeedsMigration);
        await fromString.Migrate(Ct);
        Assert.Equal(expected: 1L, actual: CountFactsMetaInHostMemdb(sharedStringName));

        await using var noFileFromOptions = await NewFacts()
            .Open(new DatabaseOptions
            {
                Path = optionsPath,
                Vfs = "memdb",
            }, Ct);
        await noFileFromOptions.Migrate(Ct);
        await using var noFileFromString = await NewFacts()
            .Open($"Data Source={stringPath};Vfs=memdb", Ct);
        await noFileFromString.Migrate(Ct);

        Assert.False(File.Exists(optionsPath));
        Assert.False(File.Exists(stringPath));
    }

    [Fact]
    public async Task AnUnknownVfsIsNamedInTheError()
    {
        var options = new DatabaseOptions
        {
            Path = DatabasePath,
            Vfs = "missing-vfs",
        };
        var fromOptions = await AssertRefused<DatabaseException>(options);
        Assert.NotEqual(expected: 0, actual: fromOptions.SqliteErrorCode);
        Assert.Contains(expectedSubstring: "missing-vfs", actualString: fromOptions.Message);

        var facts = NewFacts();
        var fromString = await Assert.ThrowsAsync<DatabaseException>(() =>
            facts.Open($"Data Source={DatabasePath};Vfs=missing-vfs", Ct));
        Assert.NotEqual(expected: 0, actual: fromString.SqliteErrorCode);
        Assert.Contains(expectedSubstring: "missing-vfs", actualString: fromString.Message);
        Assert.False(File.Exists(DatabasePath));
    }

    private static long CountFactsMetaInHostMemdb(string sharedName)
    {
        using var connection = new SqliteConnection($"Data Source={sharedName};Vfs=memdb;Pooling=False");
        connection.Open();
        using var command = connection.CreateCommand();
        command.CommandText = "SELECT COUNT(*) FROM sqlite_master WHERE name = 'facts_meta';";
        return (long) command.ExecuteScalar()!;
    }

    private async Task<TException> AssertRefused<TException>(DatabaseOptions options) where TException : Exception
    {
        var facts = NewFacts();
        var error = await Assert.ThrowsAsync<TException>(() => facts.Open(options, Ct));
        Assert.False(File.Exists(DatabasePath));
        return error;
    }

    private static FactsBuilder NewFacts()
    {
        var facts = new FactsBuilder();
        var page = facts.AddKind("Page");
        page.AddProperty<int>("Number", PropertyFlags.Key);
        return facts;
    }
}
