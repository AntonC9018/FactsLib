using Microsoft.Data.Sqlite;

namespace FactsLib.Tests;

public readonly record struct TestYear(int Value);

public sealed record MeasurementWithDouble(int Id, double Value);

public sealed record TypeMismatchFact(int Id, Guid Tag);

public abstract class BaseOverrideFact
{
    public abstract string? Label { get; }
}

public sealed class DerivedOverrideFact(int id, string label) : BaseOverrideFact
{
    public int Id { get; } = id;

    public override string Label { get; } = label;
}

public sealed record CompositeRefKey(string A, int B);

[FactKind]
public sealed record FactWithCompositeRefKey([FactKey] CompositeRefKey Key, string Label);

[FactKind]
public sealed record MultiKeyRuntimeFact([FactKey] string Group, [FactKey] int Number, string Value);

[FactKind]
public sealed record ComputedCollisionFact([FactKey] int Id, int? OptId, string Text)
{
    public int Scanner => 42;
}

internal static class UnrelatedHelper
{
    internal static int GetValue(ComputedCollisionFact fact, int offset) => fact.Id + offset;
}

public sealed class ReviewRegressionTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task ByHandCodec_RejectsUnsupportedValueTypesAndClrMismatches()
    {
        using var temp = new TempFolder();

        // Unsupported double member must fail on Open instead of being silently dropped.
        var badDouble = new FactsBuilder();
        var mk = badDouble.AddKind<MeasurementWithDouble>("Measurement");
        mk.AddProperty<int>("Id", PropertyFlags.Key);
        var doublePath = temp.PathOf("double.db");
        var doubleDb = $"Data Source={doublePath}";
        await Assert.ThrowsAsync<ArgumentException>(() => badDouble.Open(doubleDb, Ct));

        // byte[] declared for a Guid CLR member shares (Bytes, Value) storage but must fail on Open.
        var badGuid = new FactsBuilder();
        var gk = badGuid.AddKind<TypeMismatchFact>("TypeMismatch");
        gk.AddProperty<int>("Id", PropertyFlags.Key);
        gk.AddProperty<byte[]>("Tag");
        var guidPath = temp.PathOf("guid.db");
        var guidDb = $"Data Source={guidPath}";
        await Assert.ThrowsAsync<ArgumentException>(() => badGuid.Open(guidDb, Ct));
    }

    [Fact]
    public async Task DerivedOverrideProperty_HasMatchingLeafCountAndByHandParity()
    {
        Assert.Equal(expected: 2, actual: CompositeLayout.GetLeafCount(typeof(DerivedOverrideFact)));

        using var temp = new TempFolder();
        var byHand = new FactsBuilder();
        var years = byHand.PartitionKey<TestYear>();
        var byHandKind = byHand.AddKind<DerivedOverrideFact>("DerivedOverride");
        byHandKind.AddProperty<int>("Id", PropertyFlags.Key);
        byHandKind.AddProperty<string>("Label");
        var byHandPath = temp.PathOf("override-byhand.db");
        var byHandConn = $"Data Source={byHandPath}";
        await using var engine = await byHand.Open(byHandConn, Ct);
        await engine.Migrate(Ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using var part = await engine.OpenPartition(years, new TestYear(2026), openOpts, Ct);

        using (var cs = part.NewChangeSet())
        {
            cs.Record(new DerivedOverrideFact(id: 1, label: "alpha"));
            cs.Record(new DerivedOverrideFact(id: 2, label: "alpha"));
            await cs.Save(Ct);
        }

        var items = new List<Accessor<DerivedOverrideFact>>();
        await foreach (var item in part.QueryAllCurrent<DerivedOverrideFact>(Ct))
        {
            items.Add(item);
        }

        Assert.Equal(2, items.Count);
        Assert.NotEqual(items[0], items[1]);
        var first = items[0].GetValue();
        var second = items[1].GetValue();
        Assert.Equal(1, first.Id);
        Assert.Equal("alpha", first.Label);
        Assert.Equal(2, second.Id);
        Assert.Equal("alpha", second.Label);
    }

    [Fact]
    public async Task LambdaFilter_CastsExtraPropertiesAndUnrelatedGetValueWorkAccurately()
    {
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<TestYear>();
        var kind = facts.Kind<ComputedCollisionFact>();
        var scanner = kind.AddOptionalProperty<string>("Scanner");

        var dbPath = temp.PathOf("lambda.db");
        var dbConn = $"Data Source={dbPath}";
        await using var engine = await facts.Open(dbConn, Ct);
        await engine.Migrate(Ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using var part = await engine.OpenPartition(years, new TestYear(2026), openOpts, Ct);

        using (var cs = part.NewChangeSet())
        {
            var f1 = kind.NewFact(new ComputedCollisionFact(1, 10, "one"));
            f1.Set(scanner, "Canon");
            var f2 = kind.NewFact(new ComputedCollisionFact(3, null, "three"));
            f2.Set(scanner, "Epson");
            var f3 = kind.NewFact(new ComputedCollisionFact(4, 40, "four"));
            f3.Set(scanner, "Canon");
            cs.RecordRange([f1, f2, f3]);
            await cs.Save(Ct);
        }

        // Float cast must truncate (3.7 -> 3), NOT round (3.7 -> 4).
        double d = 3.7;
        var truncated = await CollectIds(part.QueryCurrent<ComputedCollisionFact>(x => x.Id == (int) d, Ct));
        Assert.Equal([3], truncated);

        // Unchecked narrowing long -> int must wrap (0x1_0000_0001L -> 1), NOT throw OverflowException.
        long big = 0x1_0000_0001L;
        var narrowed = await CollectIds(part.QueryCurrent<ComputedCollisionFact>(x => x.Id == (int) big, Ct));
        Assert.Equal([1], narrowed);

        // Explicit cast of null int? to int must throw InvalidOperationException, NOT match missing rows.
        int? nullInt = null;
        await Assert.ThrowsAsync<InvalidOperationException>(async () =>
        {
            await foreach (var _ in part.QueryCurrent<ComputedCollisionFact>(x => x.OptId == (int) nullInt!, Ct))
            {
            }
        });

        // C# computed property `Scanner` (int => 42) must not collide with extra string property `"Scanner"`.
        var computedMatches = await CollectIds(part.QueryCurrent<ComputedCollisionFact>(x => x.Scanner == 42, Ct));
        Assert.Equal([1, 3, 4], computedMatches);

        // Extra property read through Facts.GetValue must filter properly.
        var extraQuery = part.QueryCurrent<ComputedCollisionFact>(x => Facts.GetValue(x, scanner) == "Canon", Ct);
        var extraMatches = await CollectIds(extraQuery);
        Assert.Equal([1, 4], extraMatches);

        // Unrelated static method named GetValue must not be rewritten as Facts.GetValue.
        var unrelatedQuery = part.QueryCurrent<ComputedCollisionFact>(x => UnrelatedHelper.GetValue(x, 10) == 13, Ct);
        var unrelatedMatches = await CollectIds(unrelatedQuery);
        Assert.Equal([3], unrelatedMatches);
    }

    [Fact]
    public async Task AccessorEqualsAndHashCode_IncludeExtraProperties()
    {
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<TestYear>();
        var kind = facts.Kind<ComputedCollisionFact>();
        var scanner = kind.AddOptionalProperty<string>("Scanner");

        var dbPath = temp.PathOf("extra-eq.db");
        var dbConn = $"Data Source={dbPath}";
        await using var engine = await facts.Open(dbConn, Ct);
        await engine.Migrate(Ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using var p1 = await engine.OpenPartition(years, new TestYear(2025), openOpts, Ct);
        await using var p2 = await engine.OpenPartition(years, new TestYear(2026), openOpts, Ct);

        using (var cs1 = p1.NewChangeSet())
        {
            var f = kind.NewFact(new ComputedCollisionFact(1, 10, "same"));
            f.Set(scanner, "Canon");
            cs1.Record(f);
            await cs1.Save(Ct);
        }
        using (var cs2 = p2.NewChangeSet())
        {
            var f = kind.NewFact(new ComputedCollisionFact(1, 10, "same"));
            f.Set(scanner, "Epson");
            cs2.Record(f);
            await cs2.Save(Ct);
        }

        Accessor<ComputedCollisionFact> a1 = default;
        await foreach (var x in p1.QueryAllCurrent<ComputedCollisionFact>(Ct))
        {
            a1 = x;
        }
        Accessor<ComputedCollisionFact> a2 = default;
        await foreach (var x in p2.QueryAllCurrent<ComputedCollisionFact>(Ct))
        {
            a2 = x;
        }

        Assert.NotEqual(a1, a2);
        var set = new HashSet<Accessor<ComputedCollisionFact>>
        {
            a1,
            a2,
        };
        Assert.Equal(2, set.Count);
    }

    [Fact]
    public void UnpairedUtf16Surrogates_AreRejected()
    {
        const string bad = "\uD800";
        Assert.Throws<InvalidTextException>(() => Hash.Of(bad));
        Assert.Throws<InvalidTextException>(() => Fingerprint.Of(bad));

        var facts = new FactsBuilder();
        var kind = facts.AddKind("Item");
        var key = kind.AddProperty<string>("Key", PropertyFlags.Key);
        var fact = kind.NewFact();
        Assert.Throws<InvalidTextException>(() => fact.Set(key, bad));
    }

    [Fact]
    public async Task UnpairedSurrogate_IsRejectedWhenRecordingAFactAndReadingAnInputFile()
    {
        const string bad = "\uD800";
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<TestYear>();
        var folder = facts.InputFolder("docs");
        var kind = facts.Kind<ComputedCollisionFact>();

        var dbPath = temp.PathOf("surrogate.db");
        await using var engine = await facts.Open($"Data Source={dbPath}", Ct);
        await engine.Migrate(Ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
            InputFolders =
            {
                [folder] = temp.PathOf("docs"),
            },
        };
        await using var part = await engine.OpenPartition(years, new TestYear(2026), openOpts, Ct);

        using var cs = part.NewChangeSet();
        var fact = new ComputedCollisionFact(Id: 1, OptId: null, Text: bad);
        Assert.Throws<InvalidTextException>(() => cs.Record(kind.NewFact(fact)));
        await Assert.ThrowsAsync<InvalidTextException>(() => part.InputFile(folder, bad, Ct));
    }

    [Fact]
    public async Task OpenAndPartitionValidation_RejectUnsupportedSettingsAndEmptyFolders()
    {
        using var temp = new TempFolder();
        var dbPath = temp.PathOf("validate.db");

        var facts = new FactsBuilder();
        var years = facts.PartitionKey<TestYear>();
        var folder = facts.InputFolder("docs");
        facts.Kind<MultiKeyRuntimeFact>();

        Assert.Throws<ArgumentException>(() => new FactsBuilder().PartitionKey<FileContent>());

        await Assert.ThrowsAsync<ArgumentException>(() =>
            facts.Open("Data Source=:memory:;Cache=Shared", Ct));
        await Assert.ThrowsAsync<ArgumentException>(() =>
            facts.Open($"Data Source={dbPath};Mode=Memory", Ct));
        var memoryFacts = new FactsBuilder();
        await using var memory = await memoryFacts.Open("Data Source=:memory:;Cache=Private", Ct);
        foreach (var badTimeout in new[] { -5, 2_147_484, 5_000_000 })
        {
            var timeoutError = await Assert.ThrowsAsync<ArgumentOutOfRangeException>(() =>
                facts.Open($"Data Source={dbPath};Default Timeout={badTimeout}", Ct));
            Assert.Equal(expected: "connectionString", actual: timeoutError.ParamName);
            Assert.Contains(expectedSubstring: "Default Timeout", actualString: timeoutError.Message);
            Assert.DoesNotContain(expectedSubstring: "BusyTimeout", actualString: timeoutError.Message);
        }
        await using (var maxTimeout = await memoryFacts.Open("Data Source=:memory:;Default Timeout=2147483", Ct))
        {
            await maxTimeout.Migrate(Ct);
        }

        const string ignoredSettings = "Cache=Shared;Pooling=False;Foreign Keys=False;Recursive Triggers=True";
        await using var engine = await facts.Open($"Data Source={dbPath};{ignoredSettings}", Ct);
        await engine.Migrate(Ct);

        var badFolderOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
            InputFolders =
            {
                [folder] = string.Empty,
            },
        };
        await Assert.ThrowsAsync<ArgumentException>(() =>
            engine.OpenPartition(years, new TestYear(2026), badFolderOpts, Ct));
    }

    [Fact]
    public async Task GeneratedNewKeyVariantsAndSavedChangeSetReuse()
    {
        Assert.Throws<ArgumentNullException>(() => FactWithCompositeRefKey.NewKey((CompositeRefKey) null!));

        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<TestYear>();
        facts.Kind<FactWithCompositeRefKey>();
        facts.Kind<MultiKeyRuntimeFact>();

        var dbPath = temp.PathOf("keys.db");
        var dbConn = $"Data Source={dbPath}";
        await using var engine = await facts.Open(dbConn, Ct);
        await engine.Migrate(Ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using var part = await engine.OpenPartition(years, new TestYear(2026), openOpts, Ct);

        using (var cs = part.NewChangeSet())
        {
            var refKeyA = new CompositeRefKey("a", 1);
            var refKeyB = new CompositeRefKey("b", 2);
            cs.Record(new FactWithCompositeRefKey(refKeyA, "first"));
            cs.Record(new FactWithCompositeRefKey(refKeyB, "second"));
            cs.Record(new MultiKeyRuntimeFact("g1", 10, "ten"));
            cs.Record(new MultiKeyRuntimeFact("g1", 20, "twenty"));
            await cs.Save(Ct);

            // Reusing a saved ChangeSet must fail with InvalidOperationException.
            Assert.Throws<InvalidOperationException>(() =>
            {
                cs.Record(new MultiKeyRuntimeFact("g2", 1, "nope"));
            });
            Assert.Throws<InvalidOperationException>(() =>
            {
                cs.Retract(MultiKeyRuntimeFact.NewKey("g1", 10));
            });
            Assert.Throws<InvalidOperationException>(() =>
            {
                cs.Rescan([new MultiKeyRuntimeFact("g1", 10, "ten")]);
            });
            await Assert.ThrowsAsync<InvalidOperationException>(() => cs.Save(Ct));
        }

        // Retract using: composite value NewKey, in-place Accessor NewKey, multi-key NewKey, and snapshotted FactKey.
        Accessor<FactWithCompositeRefKey> secondAccessor = default;
        await foreach (var item in part.QueryAllCurrent<FactWithCompositeRefKey>(Ct))
        {
            if (item.Key.B == 2)
            {
                secondAccessor = item;
            }
        }

        FactKey<MultiKeyRuntimeFact> snapTyped = MultiKeyRuntimeFact.NewKey("g1", 10);
        FactKey snapUntyped = MultiKeyRuntimeFact.NewKey("g1", 20);
        using (var cs = part.NewChangeSet())
        {
            var retractKeyA = FactWithCompositeRefKey.NewKey(new CompositeRefKey("a", 1));
            cs.Retract(retractKeyA);
            cs.Retract(FactWithCompositeRefKey.NewKey(secondAccessor.Key));
            cs.Retract(snapTyped);
            cs.Retract(snapUntyped);
            var counts = await cs.Save(Ct);
            Assert.Equal(new ChangeCounts(0, 0, 4, 0), counts);
        }
    }

    [Fact]
    public async Task DamagedStoredRow_ThrowsDamagedDataException()
    {
        using var temp = new TempFolder();
        var dbPath = temp.PathOf("damaged-codecs.db");

        var facts = new FactsBuilder();
        var years = facts.PartitionKey<TestYear>();
        var kind = facts.AddKind("Typed");
        var id = kind.AddProperty<int>("Id", PropertyFlags.Key);
        var small = kind.AddProperty<int>("Small");

        await using (var engine = await facts.Open($"Data Source={dbPath}", Ct))
        {
            await engine.Migrate(Ct);
            var openOpts = new PartitionOptions
            {
                Mode = PartitionMode.OpenOrCreate,
            };
            await using var part = await engine.OpenPartition(years, new TestYear(2026), openOpts, Ct);
            using var cs = part.NewChangeSet();
            var f = kind.NewFact();
            f.Set(id, 1);
            f.Set(small, 5);
            cs.Record(f);
            await cs.Save(Ct);
        }

        await using (var conn = new SqliteConnection($"Data Source={dbPath}"))
        {
            await conn.OpenAsync(Ct);
            await using var cmd = conn.CreateCommand();
            cmd.CommandText = "UPDATE facts_k0_versions SET p1 = 999999999999";
            await cmd.ExecuteNonQueryAsync(Ct);
        }

        await using var reopened = await facts.Open($"Data Source={dbPath}", Ct);
        var reopenOpts = new PartitionOptions
        {
            Mode = PartitionMode.Open,
        };
        await using var part2 = await reopened.OpenPartition(years, new TestYear(2026), reopenOpts, Ct);
        await Assert.ThrowsAsync<DamagedDataException>(async () =>
        {
            await foreach (var _ in part2.QueryAllCurrent(kind, Ct))
            {
            }
        });
    }

    [Fact]
    public async Task PropertyNarrowedToInt_ThrowsValueDoesNotFitException() =>
        await AssertDoesNotFit<long, int>(999_999_999_999);

    [Fact]
    public async Task PropertyChangedToDateOnly_ThrowsValueDoesNotFitException() =>
        await AssertDoesNotFit<long, DateOnly>(999_999_999_999);

    [Fact]
    public async Task PropertyChangedToEnum_ThrowsValueDoesNotFitException() =>
        await AssertDoesNotFit<long, DayOfWeek>(999_999_999_999);

    [Fact]
    public async Task PropertyChangedToGuid_ThrowsValueDoesNotFitException() =>
        await AssertDoesNotFit<byte[], Guid>([1, 2, 3]);

    [Fact]
    public async Task GuidIsStoredInTheByteOrderOfItsText()
    {
        var guid = Guid.Parse("00112233-4455-6677-8899-aabbccddeeff");
        var expected = Convert.FromHexString("00112233445566778899AABBCCDDEEFF");
        var bytes = await StoreAndReadAs<Guid, byte[]>(guid);
        Assert.Equal(expected, bytes);
        var read = await StoreAndReadAs<byte[], Guid>(expected);
        Assert.Equal(guid, read);
    }

    // Only another host of the engine can store such a timestamp.
    [Fact]
    public void TimestampOutOfRange_ThrowsValueDoesNotFitException() =>
        Assert.Throws<ValueDoesNotFitException>(() => PropertyCodec.FromUnixTicks(long.MaxValue));

    private static async Task AssertDoesNotFit<TStored, TRead>(TStored value)
        where TStored : notnull
        where TRead : notnull =>
        await Assert.ThrowsAsync<ValueDoesNotFitException>(() => StoreAndReadAs<TStored, TRead>(value));

    /// <summary>Stores a value, then reads it back with another C# type for the same property.</summary>
    private static async Task<TRead> StoreAndReadAs<TStored, TRead>(TStored value)
        where TStored : notnull
        where TRead : notnull
    {
        using var temp = new TempFolder();
        var dbPath = temp.PathOf("unfit.db");
        var connection = $"Data Source={dbPath}";
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };

        var before = new FactsBuilder();
        var beforeYears = before.PartitionKey<TestYear>();
        var beforeKind = before.AddKind("Typed");
        var beforeId = beforeKind.AddProperty<int>("Id", PropertyFlags.Key);
        var stored = beforeKind.AddProperty<TStored>("Value");
        await using (var engine = await before.Open(connection, Ct))
        {
            await engine.Migrate(Ct);
            await using var part = await engine.OpenPartition(beforeYears, new TestYear(2026), openOpts, Ct);
            using var cs = part.NewChangeSet();
            var fact = beforeKind.NewFact();
            fact.Set(beforeId, 1);
            fact.Set(stored, value);
            cs.Record(fact);
            await cs.Save(Ct);
        }

        var after = new FactsBuilder();
        var afterYears = after.PartitionKey<TestYear>();
        var afterKind = after.AddKind("Typed");
        afterKind.AddProperty<int>("Id", PropertyFlags.Key);
        var read = afterKind.AddProperty<TRead>("Value");
        await using var reopened = await after.Open(connection, Ct);
        await reopened.Migrate(Ct);
        await using var reopenedPart = await reopened.OpenPartition(afterYears, new TestYear(2026), openOpts, Ct);
        var values = new List<TRead>();
        await foreach (var row in reopenedPart.QueryAllCurrent(afterKind, Ct))
        {
            values.Add(row.GetValue(read));
        }
        return Assert.Single(values);
    }

    [Fact]
    public void NativeCancelError_PreservesCancellationToken()
    {
        using var cts = new CancellationTokenSource();
        var error = new Native.NativeError();
        var ex = Assert.Throws<OperationCanceledException>(() =>
            Native.NativeCall.ThrowIfError(Native.FactsErrorCode.Cancelled, in error, cts.Token));
        Assert.Equal(expected: cts.Token, actual: ex.CancellationToken);
    }

    private static async Task<List<int>> CollectIds(IAsyncEnumerable<Accessor<ComputedCollisionFact>> query)
    {
        var ids = new List<int>();
        await foreach (var row in query)
        {
            ids.Add(row.Id);
        }
        return ids;
    }
}
