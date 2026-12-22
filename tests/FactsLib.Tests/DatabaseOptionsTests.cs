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
            Vfs = "mem\0db",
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
            BusyTimeout = longest + TimeSpan.FromTicks(1),
        });
        await AssertRefused<DatabaseException>(options with
        {
            Mode = DatabaseMode.OpenExisting,
        });

        var error = await AssertRefused<ArgumentException>(options with
        {
            Password = "secret",
        });
        Assert.DoesNotContain(expectedSubstring: "secret", actualString: error.ToString());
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
    public async Task TheVfsIsUsed()
    {
        // The VFS `memdb` keeps the database in memory.
        var options = new DatabaseOptions
        {
            Path = DatabasePath,
            Vfs = "memdb",
        };
        await using var fromOptions = await NewFacts()
            .Open(options, Ct);
        await fromOptions.Migrate(Ct);
        await using var fromString = await NewFacts()
            .Open($"Data Source={DatabasePath};Vfs=memdb", Ct);
        await fromString.Migrate(Ct);

        Assert.False(File.Exists(DatabasePath));
    }

    [Fact]
    public async Task AnUnknownVfsIsNamedInTheError()
    {
        var options = new DatabaseOptions
        {
            Path = DatabasePath,
            Vfs = "missing-vfs",
        };
        var error = await AssertRefused<DatabaseException>(options);
        Assert.Contains(expectedSubstring: "missing-vfs", actualString: error.Message);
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
