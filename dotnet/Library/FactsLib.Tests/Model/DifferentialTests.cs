using System.Globalization;
using System.Text;
using FactsFact = FactsLib.Fact;
using XunitFact = Xunit.FactAttribute;

namespace FactsLib.Tests.Model;

public sealed class DifferentialTests
{
    public enum SampleCategory
    {
        Alpha = 0,
        Beta = 1,
        Gamma = 2,
        Delta = 17,
    }

    [Theory]
    [InlineData(1)]
    [InlineData(2)]
    [InlineData(3)]
    [InlineData(4)]
    [InlineData(5)]
    public async Task RandomizedOperationsMatchReferenceModel(int seed)
    {
        var ct = TestContext.Current.CancellationToken;
        using var env = await TestHarness.Create(ct);

        var rng = new Random(seed);
        var partitions = env.PartitionSpecs;
        var activePartitions = new List<PartitionPair>();

        foreach (var spec in partitions)
        {
            activePartitions.Add(await env.OpenPartition(spec, PartitionMode.Create, ct));
        }

        var files = env.SeedFiles();
        var allTypesKeyPool = BuildAllTypesKeyPool();
        var noteKeyPool = BuildNoteKeyPool();

        var stepCount = 80 + (seed * 8);
        for (var step = 0; step < stepCount; step++)
        {
            var target = activePartitions[rng.Next(activePartitions.Count)];
            var note = $"step-{step}-op-{rng.Next(100)}";
            var opCount = 1 + rng.Next(4);

            using var realCs = target.Real.NewChangeSet();
            var modelCs = target.Model.NewChangeSet();

            for (var op = 0; op < opCount; op++)
            {
                var opNote = $"{note}-{op}";
                var kindRoll = rng.Next(100);
                if (kindRoll < 70)
                {
                    AddRandomAllTypesOp(rng, env, realCs, modelCs, allTypesKeyPool, files, opNote);
                }
                else
                {
                    AddRandomNoteOp(rng, env, realCs, modelCs, noteKeyPool, files, opNote);
                }
            }

            // Periodically inject an explicit record-then-retract or note-only/mtime-only change.
            if (step % 9 == 0)
            {
                var key = allTypesKeyPool[rng.Next(allTypesKeyPool.Length)];
                var row = GenerateAllTypesRow(rng, key, files);
                env.RecordAllTypes(realCs, modelCs, row, $"rec-ret-a-{step}");
                env.RetractAllTypes(realCs, modelCs, key, $"rec-ret-b-{step}");
            }
            if (step % 11 == 0)
            {
                var existing = target.Model.QueryAllCurrent("AllTypes");
                if (existing.Count > 0)
                {
                    var chosen = existing[rng.Next(existing.Count)];
                    var copy = new Dictionary<string, object?>(chosen.Values, StringComparer.Ordinal);
                    if (copy["FileVal"] is FactFile oldFile && rng.Next(2) == 0)
                    {
                        var touched = await env.TouchFileMtime(target, oldFile, ct);
                        copy["FileVal"] = touched;
                    }
                    env.RecordAllTypes(realCs, modelCs, copy, $"unchanged-note-{step}");
                }
            }

            var recordedAt = DateTimeOffset.UtcNow;
            var realCounts = await realCs.Save(ct);
            var modelCounts = modelCs.Save(recordedAt);

            Assert.True(modelCs.Saved);
            Assert.Equal(expected: modelCounts, actual: realCounts);

            // Verify every kind in every partition after every Save.
            foreach (var pair in activePartitions)
            {
                await env.AssertAllCurrentEqual(pair, ct);
            }

            // Run 4 random composite filter queries on the mutated partition.
            for (var q = 0; q < 4; q++)
            {
                if (q < 3)
                {
                    var filterPair = BuildRandomAllTypesFilter(rng, env, allTypesKeyPool, files);
                    await env.AssertAllTypesQueryEqual(target, filterPair.Real, filterPair.Model, ct);
                }
                else
                {
                    var filterPair = BuildRandomNoteFilter(rng, env, noteKeyPool, files);
                    await env.AssertNoteQueryEqual(target, filterPair.Real, filterPair.Model, ct);
                }
            }

            // Mid-run reopen from disk once per seed.
            if (step == stepCount / 2)
            {
                await env.ReopenDatabase(ct);
                activePartitions.Clear();
                foreach (var spec in partitions)
                {
                    activePartitions.Add(await env.OpenPartition(spec, PartitionMode.Open, ct));
                }
                foreach (var pair in activePartitions)
                {
                    await env.AssertAllCurrentEqual(pair, ct);
                }
            }
        }
    }

    [XunitFact]
    public async Task ReopenDatabaseFromDiskMatchesModel()
    {
        var ct = TestContext.Current.CancellationToken;
        using var env = await TestHarness.Create(ct);

        var p0 = await env.OpenPartition(env.PartitionSpecs[0], PartitionMode.Create, ct);
        var p1 = await env.OpenPartition(env.PartitionSpecs[1], PartitionMode.Create, ct);
        var files = env.SeedFiles();

        var key1 = new AllTypesKey(1, "short");
        var key2 = new AllTypesKey(2, "this-key-is-definitely-longer-than-thirty-two-bytes-long");
        var key3 = new AllTypesKey(3, new string('é', 16)); // 16 chars, 32 UTF-8 bytes

        using (var cs = p0.Real.NewChangeSet())
        {
            var mcs = p0.Model.NewChangeSet();
            var row1 = BuildFixedAllTypesRow(key1, files[0], optNull: false, variant: 1);
            var row2 = BuildFixedAllTypesRow(key2, files[1], optNull: true, variant: 2);
            var row3 = BuildFixedAllTypesRow(key3, files[2], optNull: false, variant: 3);
            env.RecordAllTypes(cs, mcs, row1, "init-1");
            env.RecordAllTypes(cs, mcs, row2, "init-2");
            env.RecordAllTypes(cs, mcs, row3, "init-3");
            var modelCounts = mcs.Save(DateTimeOffset.UtcNow);
            var realCounts = await cs.Save(ct);
            Assert.Equal(expected: modelCounts, actual: realCounts);
        }

        using (var cs = p1.Real.NewChangeSet())
        {
            var mcs = p1.Model.NewChangeSet();
            var p1Row = BuildFixedAllTypesRow(key1, files[2], optNull: true, variant: 9);
            env.RecordAllTypes(cs, mcs, p1Row, "p1-init");
            var modelCounts = mcs.Save(DateTimeOffset.UtcNow);
            var realCounts = await cs.Save(ct);
            Assert.Equal(expected: modelCounts, actual: realCounts);
        }

        await env.ReopenDatabase(ct);

        var rp0 = await env.OpenPartition(env.PartitionSpecs[0], PartitionMode.Open, ct);
        var rp1 = await env.OpenPartition(env.PartitionSpecs[1], PartitionMode.Open, ct);
        await env.AssertAllCurrentEqual(rp0, ct);
        await env.AssertAllCurrentEqual(rp1, ct);

        var expectedText = LongTextVariant(2);
        var rf = env.AllTypesTextVal.EqualTo(expectedText) & env.AllTypesOptInt.IsMissing();
        var mfLeft = ModelFilter.EqualsValue("TextVal", expectedText);
        var mfRight = ModelFilter.IsMissing("OptInt");
        var mf = ModelFilter.And(left: mfLeft, right: mfRight);
        await env.AssertAllTypesQueryEqual(rp0, rf, mf, ct);
    }

    [XunitFact]
    public async Task FailedSaveLeavesStateUnchangedAndChangeSetRetryable()
    {
        var ct = TestContext.Current.CancellationToken;
        using var env = await TestHarness.Create(ct);

        var pair = await env.OpenPartition(env.PartitionSpecs[0], PartitionMode.Create, ct);
        var files = env.SeedFiles();
        var key1 = new AllTypesKey(10, "base");
        var key2 = new AllTypesKey(11, "pending");

        using (var cs = pair.Real.NewChangeSet())
        {
            var mcs = pair.Model.NewChangeSet();
            var seedRow = BuildFixedAllTypesRow(key1, files[0], optNull: false, variant: 1);
            env.RecordAllTypes(cs, mcs, seedRow, "seed");
            var modelCounts = mcs.Save(DateTimeOffset.UtcNow);
            var realCounts = await cs.Save(ct);
            Assert.Equal(expected: modelCounts, actual: realCounts);
        }

        // Model atomic failure: missing required property leaves model untouched & Saved == false.
        var badModelCs = pair.Model.NewChangeSet();
        var validFirstRow = BuildFixedAllTypesRow(key2, files[1], optNull: true, variant: 2);
        var incompleteRow = new Dictionary<string, object?>
        {
            ["Id"] = 999,
        };
        badModelCs.Record("AllTypes", validFirstRow, "valid-first");
        badModelCs.Record("AllTypes", incompleteRow, "missing-required");
        Assert.Throws<ArgumentException>(() => badModelCs.Save(DateTimeOffset.UtcNow));
        Assert.False(badModelCs.Saved);
        Assert.Single(pair.Model.QueryAllCurrent("AllTypes"));

        // Real engine cancelled Save leaves DB untouched & ChangeSet retryable with fresh token.
        using (var retryCs = pair.Real.NewChangeSet())
        {
            var retryModelCs = pair.Model.NewChangeSet();
            var retryRow = BuildFixedAllTypesRow(key2, files[1], optNull: true, variant: 2);
            env.RecordAllTypes(retryCs, retryModelCs, retryRow, "retry");

            using var cancelledSource = new CancellationTokenSource();
            await cancelledSource.CancelAsync();
            await Assert.ThrowsAnyAsync<OperationCanceledException>(
                () => retryCs.Save(cancelledSource.Token));

            // Still only key1 in real DB.
            await env.AssertAllCurrentEqual(pair, ct);

            // Retrying the same ChangeSet succeeds.
            var realCounts = await retryCs.Save(ct);
            var modelCounts = retryModelCs.Save(DateTimeOffset.UtcNow);
            Assert.Equal(expected: modelCounts, actual: realCounts);
            Assert.True(retryModelCs.Saved);
            await env.AssertAllCurrentEqual(pair, ct);
        }
    }

    [XunitFact]
    public async Task PartitionModeAndIsolationMatchModel()
    {
        var ct = TestContext.Current.CancellationToken;
        using var env = await TestHarness.Create(ct);

        var p0Spec = env.PartitionSpecs[0];
        var p1Spec = env.PartitionSpecs[1];

        await Assert.ThrowsAsync<PartitionNotFoundException>(() => env.OpenPartition(p0Spec, PartitionMode.Open, ct));
        Assert.Throws<PartitionNotFoundException>(() => env.Model.OpenPartition(p0Spec.ToModelKey(), PartitionMode.Open));

        var p0 = await env.OpenPartition(p0Spec, PartitionMode.Create, ct);
        await Assert.ThrowsAsync<PartitionExistsException>(() => env.OpenPartition(p0Spec, PartitionMode.Create, ct));
        Assert.Throws<PartitionExistsException>(() => env.Model.OpenPartition(p0Spec.ToModelKey(), PartitionMode.Create));

        var p0Again = await env.OpenPartition(p0Spec, PartitionMode.OpenOrCreate, ct);
        var p1 = await env.OpenPartition(p1Spec, PartitionMode.OpenOrCreate, ct);
        var files = env.SeedFiles();
        var sharedKey = new AllTypesKey(42, "shared");

        using (var cs = p0.Real.NewChangeSet())
        {
            var mcs = p0.Model.NewChangeSet();
            var sharedRow = BuildFixedAllTypesRow(sharedKey, files[0], optNull: false, variant: 1);
            env.RecordAllTypes(cs, mcs, sharedRow, "p0");
            var modelCounts = mcs.Save(DateTimeOffset.UtcNow);
            var realCounts = await cs.Save(ct);
            Assert.Equal(expected: modelCounts, actual: realCounts);
        }

        // p1 does not see p0's fact.
        await env.AssertAllCurrentEqual(p1, ct);
        Assert.Empty(p1.Model.QueryAllCurrent("AllTypes"));
        // p0Again sees p0's fact.
        await env.AssertAllCurrentEqual(p0Again, ct);
        Assert.Single(p0Again.Model.QueryAllCurrent("AllTypes"));
    }

    [XunitFact]
    public async Task RetractRecordRescanEdgeCasesMatchModel()
    {
        var ct = TestContext.Current.CancellationToken;
        using var env = await TestHarness.Create(ct);

        var pair = await env.OpenPartition(env.PartitionSpecs[0], PartitionMode.Create, ct);
        var files = env.SeedFiles();
        var kNever = new AllTypesKey(1, "never");
        var kA = new AllTypesKey(2, "alpha");
        var kB = new AllTypesKey(3, "beta");

        var expectedUnchangedOnly = Counts.Of(unchanged: 1);
        var expectedRetractedOnly = Counts.Of(retracted: 1);
        var expectedAddedOnly = Counts.Of(added: 1);

        // Retract of never-recorded fact -> Unchanged, no version written.
        using (var cs = pair.Real.NewChangeSet())
        {
            var mcs = pair.Model.NewChangeSet();
            env.RetractAllTypes(cs, mcs, kNever, "ret-never");
            var counts = await cs.Save(ct);
            var mCounts = mcs.Save(DateTimeOffset.UtcNow);
            Assert.Equal(expected: expectedUnchangedOnly, actual: mCounts);
            Assert.Equal(expected: mCounts, actual: counts);
            var neverKey = kNever.ToModelKey();
            Assert.Empty(pair.Model.GetVersionLog("AllTypes", neverKey));
            await env.AssertAllCurrentEqual(pair, ct);
        }

        // Record + Retract of never-recorded fact in one save -> Unchanged, no version written.
        using (var cs = pair.Real.NewChangeSet())
        {
            var mcs = pair.Model.NewChangeSet();
            var neverRow = BuildFixedAllTypesRow(kNever, files[0], optNull: true, variant: 1);
            env.RecordAllTypes(cs, mcs, neverRow, "add-never");
            env.RetractAllTypes(cs, mcs, kNever, "cancel-never");
            var counts = await cs.Save(ct);
            var mCounts = mcs.Save(DateTimeOffset.UtcNow);
            Assert.Equal(expected: expectedUnchangedOnly, actual: mCounts);
            Assert.Equal(expected: mCounts, actual: counts);
            var neverKey = kNever.ToModelKey();
            Assert.Empty(pair.Model.GetVersionLog("AllTypes", neverKey));
            await env.AssertAllCurrentEqual(pair, ct);
        }

        // Add kA and kB.
        var rowA = BuildFixedAllTypesRow(kA, files[0], optNull: false, variant: 1);
        var rowB = BuildFixedAllTypesRow(kB, files[1], optNull: true, variant: 2);
        using (var cs = pair.Real.NewChangeSet())
        {
            var mcs = pair.Model.NewChangeSet();
            env.RecordAllTypes(cs, mcs, rowA, "add-a");
            env.RecordAllTypes(cs, mcs, rowB, "add-b");
            var modelCounts = mcs.Save(DateTimeOffset.UtcNow);
            var realCounts = await cs.Save(ct);
            Assert.Equal(expected: modelCounts, actual: realCounts);
        }

        var originalFactIdA = pair.Model.QueryAllCurrent("AllTypes")
            .Single(f => f.Key.Values[0] is 2)
            .FactId;

        // Note-only and mtime-only re-record -> Unchanged, no new version written, original mtime preserved.
        var touchedFile = await env.TouchFileMtime(pair, files[0], ct);
        var rowATouched = new Dictionary<string, object?>(rowA, StringComparer.Ordinal)
        {
            ["FileVal"] = touchedFile,
        };
        using (var cs = pair.Real.NewChangeSet())
        {
            var mcs = pair.Model.NewChangeSet();
            env.RecordAllTypes(cs, mcs, rowATouched, "new-note-and-mtime");
            var counts = await cs.Save(ct);
            var mCounts = mcs.Save(DateTimeOffset.UtcNow);
            Assert.Equal(expected: expectedUnchangedOnly, actual: mCounts);
            Assert.Equal(expected: mCounts, actual: counts);
            var aKey = kA.ToModelKey();
            Assert.Single(pair.Model.GetVersionLog("AllTypes", aKey));
            await env.AssertAllCurrentEqual(pair, ct);
        }

        // Retract kA twice: first Retracted, second Unchanged.
        using (var cs = pair.Real.NewChangeSet())
        {
            var mcs = pair.Model.NewChangeSet();
            env.RetractAllTypes(cs, mcs, kA, "ret-a-1");
            var mCounts = mcs.Save(DateTimeOffset.UtcNow);
            var realCounts = await cs.Save(ct);
            Assert.Equal(expected: expectedRetractedOnly, actual: mCounts);
            Assert.Equal(expected: expectedRetractedOnly, actual: realCounts);
        }
        using (var cs = pair.Real.NewChangeSet())
        {
            var mcs = pair.Model.NewChangeSet();
            env.RetractAllTypes(cs, mcs, kA, "ret-a-2");
            var mCounts = mcs.Save(DateTimeOffset.UtcNow);
            var realCounts = await cs.Save(ct);
            Assert.Equal(expected: expectedUnchangedOnly, actual: mCounts);
            Assert.Equal(expected: expectedUnchangedOnly, actual: realCounts);
            var aKey = kA.ToModelKey();
            var logCount = pair.Model.GetVersionLog("AllTypes", aKey).Count;
            Assert.Equal(expected: 2, actual: logCount);
        }

        // Rescan omitting both kA (already retracted) and kB (present): kA NOT counted in Unchanged!
        using (var cs = pair.Real.NewChangeSet())
        {
            var mcs = pair.Model.NewChangeSet();
            env.RescanAllTypes(cs, mcs, [], "empty-rescan");
            var counts = await cs.Save(ct);
            var mCounts = mcs.Save(DateTimeOffset.UtcNow);
            Assert.Equal(expected: expectedRetractedOnly, actual: mCounts);
            Assert.Equal(expected: mCounts, actual: counts);
            await env.AssertAllCurrentEqual(pair, ct);
        }

        // Re-record previously retracted kA -> Added, reuses FactId in reference model.
        using (var cs = pair.Real.NewChangeSet())
        {
            var mcs = pair.Model.NewChangeSet();
            env.RecordAllTypes(cs, mcs, rowA, "re-add-a");
            var counts = await cs.Save(ct);
            var mCounts = mcs.Save(DateTimeOffset.UtcNow);
            Assert.Equal(expected: expectedAddedOnly, actual: mCounts);
            Assert.Equal(expected: mCounts, actual: counts);
            var currentA = Assert.Single(pair.Model.QueryAllCurrent("AllTypes"));
            Assert.Equal(expected: originalFactIdA, actual: currentA.FactId);
            var aKey = kA.ToModelKey();
            var logCount = pair.Model.GetVersionLog("AllTypes", aKey).Count;
            Assert.Equal(expected: 3, actual: logCount);
            await env.AssertAllCurrentEqual(pair, ct);
        }

        // Record before Rescan is overridden by Rescan; Record/Retract after Rescan takes effect.
        using (var cs = pair.Real.NewChangeSet())
        {
            var mcs = pair.Model.NewChangeSet();
            var kC = new AllTypesKey(4, "gamma");
            var rowC = BuildFixedAllTypesRow(kC, files[2], optNull: false, variant: 3);
            env.RecordAllTypes(cs, mcs, rowB, "before-rescan-wiped");
            env.RescanAllTypes(cs, mcs, [rowA], "rescan-keeps-a");
            env.RecordAllTypes(cs, mcs, rowC, "after-rescan-adds-c");
            env.RetractAllTypes(cs, mcs, kA, "after-rescan-retracts-a");
            var counts = await cs.Save(ct);
            var mCounts = mcs.Save(DateTimeOffset.UtcNow);
            var expected = Counts.Of(added: 1, retracted: 1);
            Assert.Equal(expected: expected, actual: mCounts);
            Assert.Equal(expected: mCounts, actual: counts);
            await env.AssertAllCurrentEqual(pair, ct);
        }
    }

    public sealed record LambdaAllTypesRow(
        int Id,
        string KeyText,
        long LongVal,
        bool BoolVal,
        SampleCategory Category,
        DateTimeOffset Timestamp,
        DateOnly Date,
        Guid Token,
        string TextVal,
        byte[] BytesVal,
        FactFile FileVal,
        Hash<string> TextHash,
        Hash<byte[]> BytesHash,
        Fingerprint<string> TextFp,
        Fingerprint<byte[]> BytesFp,
        int? OptInt,
        long? OptLong,
        bool? OptBool,
        SampleCategory? OptCategory,
        DateTimeOffset? OptTimestamp,
        DateOnly? OptDate,
        Guid? OptToken,
        string? OptText,
        byte[]? OptBytes,
        FactFile? OptFile,
        Hash<string>? OptTextHash,
        Hash<byte[]>? OptBytesHash,
        Fingerprint<string>? OptTextFp,
        Fingerprint<byte[]>? OptBytesFp);

    [XunitFact]
    public async Task MultiPageAndLambdaQueriesMatchReferenceModel()
    {
        var ct = TestContext.Current.CancellationToken;
        using var env = await TestHarness.Create(ct);

        var pair = await env.OpenPartition(env.PartitionSpecs[0], PartitionMode.Create, ct);
        var files = env.SeedFiles();
        var rng = new Random(42);
        const int rowCount = 300;

        using (var cs = pair.Real.NewChangeSet())
        {
            var mcs = pair.Model.NewChangeSet();
            var rows = new List<Dictionary<string, object?>>(rowCount);
            for (var i = 0; i < rowCount; i++)
            {
                var key = new AllTypesKey(i, $"row-{i:D4}");
                rows.Add(GenerateAllTypesRow(rng, key, files));
            }
            env.RecordAllTypesRange(cs, mcs, rows, "multi-page-seed");
            var modelCounts = mcs.Save(DateTimeOffset.UtcNow);
            var realCounts = await cs.Save(ct);
            Assert.Equal(expected: modelCounts, actual: realCounts);
        }

        // Full multi-page QueryAllCurrent (>256 rows).
        await env.AssertAllCurrentEqual(pair, ct);

        // Filtered multi-page QueryCurrent across page boundaries.
        var boolReal = env.AllTypesBoolVal.EqualTo(true);
        var boolModel = ModelFilter.EqualsValue("BoolVal", true);
        var boolFilter = new FilterPair(Real: boolReal, Model: boolModel);
        await env.AssertAllTypesQueryEqual(pair, boolFilter.Real, boolFilter.Model, ct);

        for (var q = 0; q < 10; q++)
        {
            var filterPair = BuildRandomAllTypesFilter(rng, env, [new(0, "row-0000"), new(150, "row-0150"), new(299, "row-0299")], files);
            await env.AssertAllTypesQueryEqual(pair, filterPair.Real, filterPair.Model, ct);
        }

        // Lambda filter overloads on the same data via a dedicated typed engine.
        var folderName = $"factslib-lambda-diff-{Guid.NewGuid():N}";
        var lambdaDir = Path.Combine(path1: TempFolder.TempRoot, path2: folderName);
        Directory.CreateDirectory(lambdaDir);
        try
        {
            var lambdaDb = Path.Combine(lambdaDir, "lambda.db");
            var lambdaAssets = Path.Combine(lambdaDir, "assets");
            Directory.CreateDirectory(lambdaAssets);
            var sampleBytes = "lambda-asset"u8.ToArray();
            File.WriteAllBytes(Path.Combine(lambdaAssets, "a.bin"), sampleBytes);

            var builder = new FactsBuilder();
            var folder = builder.InputFolder("assets");
            var pk = builder.PartitionKey<int>();
            var kind = builder.AddKind<LambdaAllTypesRow>("AllTypes");
            kind.AddProperty<int>("Id", PropertyFlags.Key);
            kind.AddProperty<string>("KeyText", PropertyFlags.Key);
            kind.AddProperty<long>("LongVal");
            kind.AddProperty<bool>("BoolVal");
            kind.AddProperty<SampleCategory>("Category");
            kind.AddProperty<DateTimeOffset>("Timestamp");
            kind.AddProperty<DateOnly>("Date");
            kind.AddProperty<Guid>("Token");
            kind.AddProperty<string>("TextVal");
            kind.AddProperty<byte[]>("BytesVal");
            kind.AddProperty<FactFile>("FileVal");
            kind.AddProperty<Hash<string>>("TextHash");
            kind.AddProperty<Hash<byte[]>>("BytesHash");
            kind.AddProperty<Fingerprint<string>>("TextFp");
            kind.AddProperty<Fingerprint<byte[]>>("BytesFp");
            kind.AddOptionalProperty<int>("OptInt");
            kind.AddOptionalProperty<long>("OptLong");
            kind.AddOptionalProperty<bool>("OptBool");
            kind.AddOptionalProperty<SampleCategory>("OptCategory");
            kind.AddOptionalProperty<DateTimeOffset>("OptTimestamp");
            kind.AddOptionalProperty<DateOnly>("OptDate");
            kind.AddOptionalProperty<Guid>("OptToken");
            kind.AddOptionalProperty<string>("OptText");
            kind.AddOptionalProperty<byte[]>("OptBytes");
            kind.AddOptionalProperty<FactFile>("OptFile");
            kind.AddOptionalProperty<Hash<string>>("OptTextHash");
            kind.AddOptionalProperty<Hash<byte[]>>("OptBytesHash");
            kind.AddOptionalProperty<Fingerprint<string>>("OptTextFp");
            kind.AddOptionalProperty<Fingerprint<byte[]>>("OptBytesFp");
            FactKind<LambdaAllTypesRow> rows = kind;

            await using var engine = await builder.Open($"Data Source={lambdaDb}", TestHandlers.Migrate, ct);
            var opts = new PartitionOptions
            {
                Mode = PartitionMode.OpenOrCreate,
            };
            opts.InputFolders[folder] = lambdaAssets;
            await using var part = await engine.OpenPartition(pk, 1, opts, ct);
            var file = await part.InputFile(folder, "a.bin", ct);

            var expectedList = new List<LambdaAllTypesRow>(rowCount);
            var dates = DatePool();
            var timestamps = TimestampPool();
            var guids = GuidPool();
            var texts = TextPool();
            var bytesPool = BytesPool();
            var categories = Enum.GetValues<SampleCategory>();
            for (var i = 0; i < rowCount; i++)
            {
                var t = texts[rng.Next(texts.Length)];
                var b = bytesPool[rng.Next(bytesPool.Length)];
                var longVal = (i % 4) * 10_000_000_000L;
                var textHash = Hash.Of(t);
                var bytesHash = Hash.Of(b);
                var textFp = Fingerprint.Of(t);
                var bytesFp = Fingerprint.Of(b);
                var optInt = rng.Next(2) == 0 ? (int?) null : i % 5;
                var optLong = rng.Next(2) == 0 ? (long?) null : (i % 5) * 100L;
                var optBool = rng.Next(2) == 0 ? (bool?) null : i % 3 == 0;
                var optCategory = rng.Next(2) == 0 ? (SampleCategory?) null : categories[i % categories.Length];
                var optDate = rng.Next(2) == 0 ? (DateOnly?) null : dates[rng.Next(dates.Length)];
                var optTs = rng.Next(2) == 0 ? (DateTimeOffset?) null : timestamps[rng.Next(timestamps.Length)];
                var optToken = rng.Next(2) == 0 ? (Guid?) null : guids[rng.Next(guids.Length)];
                var optText = rng.Next(2) == 0 ? null : t;
                var optBytes = rng.Next(2) == 0 ? null : b.ToArray();
                var optFile = rng.Next(2) == 0 ? null : file;
                var optHash = rng.Next(2) == 0 ? (Hash<string>?) null : textHash;
                var optBytesHash = rng.Next(2) == 0 ? (Hash<byte[]>?) null : bytesHash;
                var optFp = rng.Next(2) == 0 ? (Fingerprint<string>?) null : textFp;
                var optBytesFp = rng.Next(2) == 0 ? (Fingerprint<byte[]>?) null : bytesFp;
                var row = new LambdaAllTypesRow(
                    Id: i,
                    KeyText: $"k-{i}",
                    LongVal: longVal,
                    BoolVal: i % 2 == 0,
                    Category: categories[i % categories.Length],
                    Timestamp: timestamps[i % timestamps.Length],
                    Date: dates[i % dates.Length],
                    Token: guids[i % guids.Length],
                    TextVal: t,
                    BytesVal: b.ToArray(),
                    FileVal: file,
                    TextHash: textHash,
                    BytesHash: bytesHash,
                    TextFp: textFp,
                    BytesFp: bytesFp,
                    OptInt: optInt,
                    OptLong: optLong,
                    OptBool: optBool,
                    OptCategory: optCategory,
                    OptTimestamp: optTs,
                    OptDate: optDate,
                    OptToken: optToken,
                    OptText: optText,
                    OptBytes: optBytes,
                    OptFile: optFile,
                    OptTextHash: optHash,
                    OptBytesHash: optBytesHash,
                    OptTextFp: optFp,
                    OptBytesFp: optBytesFp);
                expectedList.Add(row);
            }

            using (var cs = part.NewChangeSet())
            {
                cs.RecordRange(expectedList);
                await cs.Save(ct);
            }

            var targetDate = dates[1];
            var targetTs = timestamps[1];
            var targetGuid = guids[1];
            var targetHash = Hash.Of(texts[1]);
            var targetFp = Fingerprint.Of(texts[1]);

            await AssertLambdaMatch(
                part,
                rows,
                expectedList,
                r => r.LongVal == 10_000_000_000L && r.BoolVal == true,
                ct);
            await AssertLambdaMatch(
                part,
                rows,
                expectedList,
                r => r.TextHash == targetHash || r.TextFp == targetFp,
                ct);
            await AssertLambdaMatch(
                part,
                rows,
                expectedList,
                r => r.OptDate == targetDate || r.OptTimestamp == targetTs,
                ct);
            await AssertLambdaMatch(
                part,
                rows,
                expectedList,
                r => r.OptToken == targetGuid && r.OptTextHash == targetHash,
                ct);
            await AssertLambdaMatch(
                part,
                rows,
                expectedList,
                r => r.OptTextFp == targetFp || r.OptDate == null,
                ct);
        }
        finally
        {
            if (Directory.Exists(lambdaDir))
            {
                Directory.Delete(lambdaDir, recursive: true);
            }
        }

        static async Task AssertLambdaMatch(
            Partition p,
            FactKind<LambdaAllTypesRow> kind,
            List<LambdaAllTypesRow> expectedRows,
            System.Linq.Expressions.Expression<Func<LambdaAllTypesRow, bool>> expr,
            CancellationToken token)
        {
            var expected = expectedRows.Where(expr.Compile())
                .Select(static r => TestHarness.FormatRow(ToLambdaRowDictionary(r)))
                .ToList();
            var actual = new List<string>();
            await using var found = p.QueryCurrent(kind.Filter(expr), token);
            await foreach (var row in found)
            {
                var dict = ToLambdaRowDictionary(row.GetValue());
                actual.Add(TestHarness.FormatRow(dict));
            }
            Assert.Equal(expected: expected.Count, actual: actual.Count);
            TestHarness.AssertCanonicalSetEqual(expected: expected, actual: actual, label: $"Lambda query {expr}");
        }

        static Dictionary<string, object?> ToLambdaRowDictionary(LambdaAllTypesRow r)
        {
            return new Dictionary<string, object?>(StringComparer.Ordinal)
            {
                ["Id"] = r.Id,
                ["KeyText"] = r.KeyText,
                ["LongVal"] = r.LongVal,
                ["BoolVal"] = r.BoolVal,
                ["Category"] = r.Category,
                ["Timestamp"] = r.Timestamp,
                ["Date"] = r.Date,
                ["Token"] = r.Token,
                ["TextVal"] = r.TextVal,
                ["BytesVal"] = r.BytesVal,
                ["FileVal"] = r.FileVal,
                ["TextHash"] = r.TextHash,
                ["BytesHash"] = r.BytesHash,
                ["TextFp"] = r.TextFp,
                ["BytesFp"] = r.BytesFp,
                ["OptInt"] = r.OptInt,
                ["OptLong"] = r.OptLong,
                ["OptBool"] = r.OptBool,
                ["OptCategory"] = r.OptCategory,
                ["OptTimestamp"] = r.OptTimestamp,
                ["OptDate"] = r.OptDate,
                ["OptToken"] = r.OptToken,
                ["OptText"] = r.OptText,
                ["OptBytes"] = r.OptBytes,
                ["OptFile"] = r.OptFile,
                ["OptTextHash"] = r.OptTextHash,
                ["OptBytesHash"] = r.OptBytesHash,
                ["OptTextFp"] = r.OptTextFp,
                ["OptBytesFp"] = r.OptBytesFp,
            };
        }
    }

    private static AllTypesKey[] BuildAllTypesKeyPool()
    {
        return
        [
            new(1, "k1"),
            new(2, "short-key"),
            new(3, new string('a', 31)),
            new(4, new string('b', 32)),
            new(5, new string('c', 45)),
            new(6, new string('é', 16)), // 16 chars, 32 UTF-8 bytes
            new(7, "k-emoji-🔥🚀"),
            new(8, "k-shared"),
        ];
    }

    private static string[] BuildNoteKeyPool()
    {
        return
        [
            "n1",
            "n2",
            "note-exactly-thirty-two-bytes!!!",
            "note-longer-than-thirty-two-bytes-0123456789",
            new('ñ', 16), // 32 UTF-8 bytes
            "n6",
        ];
    }

    private static void AddRandomAllTypesOp(
        Random rng,
        TestHarness env,
        ChangeSet realCs,
        ModelChangeSet modelCs,
        AllTypesKey[] keyPool,
        FactFile[] files,
        string note)
    {
        var roll = rng.Next(100);
        if (roll < 35)
        {
            var key = keyPool[rng.Next(keyPool.Length)];
            var row = GenerateAllTypesRow(rng, key, files);
            env.RecordAllTypes(realCs, modelCs, row, note);
        }
        else if (roll < 55)
        {
            var count = 1 + rng.Next(4);
            var rows = new List<Dictionary<string, object?>>(count);
            for (var i = 0; i < count; i++)
            {
                var key = keyPool[rng.Next(keyPool.Length)]; // Duplicates allowed.
                rows.Add(GenerateAllTypesRow(rng, key, files));
            }
            env.RecordAllTypesRange(realCs, modelCs, rows, note);
        }
        else if (roll < 70)
        {
            var key = keyPool[rng.Next(keyPool.Length)];
            env.RetractAllTypes(realCs, modelCs, key, note);
        }
        else if (roll < 85)
        {
            var count = 1 + rng.Next(3);
            var keys = new List<AllTypesKey>(count);
            for (var i = 0; i < count; i++)
            {
                var key = keyPool[rng.Next(keyPool.Length)];
                keys.Add(key);
            }
            env.RetractAllTypesRange(realCs, modelCs, keys, note);
        }
        else
        {
            var count = rng.Next(5); // Includes empty rescan.
            var rows = new List<Dictionary<string, object?>>(count);
            for (var i = 0; i < count; i++)
            {
                var key = keyPool[rng.Next(keyPool.Length)];
                rows.Add(GenerateAllTypesRow(rng, key, files));
            }
            env.RescanAllTypes(realCs, modelCs, rows, note);
        }
    }

    private static void AddRandomNoteOp(
        Random rng,
        TestHarness env,
        ChangeSet realCs,
        ModelChangeSet modelCs,
        string[] keyPool,
        FactFile[] files,
        string note)
    {
        var roll = rng.Next(100);
        if (roll < 45)
        {
            var key = keyPool[rng.Next(keyPool.Length)];
            var row = GenerateNoteRow(rng, key, files);
            env.RecordNote(realCs, modelCs, row, note);
        }
        else if (roll < 70)
        {
            var key = keyPool[rng.Next(keyPool.Length)];
            env.RetractNote(realCs, modelCs, name: key, note: note);
        }
        else
        {
            var count = rng.Next(4);
            var rows = new List<Dictionary<string, object?>>(count);
            for (var i = 0; i < count; i++)
            {
                var key = keyPool[rng.Next(keyPool.Length)];
                rows.Add(GenerateNoteRow(rng, key, files));
            }
            env.RescanNotes(realCs, modelCs, rows, note);
        }
    }

    private static Dictionary<string, object?> GenerateAllTypesRow(
        Random rng,
        AllTypesKey key,
        FactFile[] files)
    {
        var textChoices = TextPool();
        var bytesChoices = BytesPool();
        var categoryChoices = Enum.GetValues<SampleCategory>();
        var dateChoices = DatePool();
        var timestampChoices = TimestampPool();
        var guidChoices = GuidPool();

        var textVal = textChoices[rng.Next(textChoices.Length)];
        var bytesVal = bytesChoices[rng.Next(bytesChoices.Length)];
        var optText = rng.Next(3) == 0 ? null : textChoices[rng.Next(textChoices.Length)];
        var optBytes = rng.Next(3) == 0 ? null : bytesChoices[rng.Next(bytesChoices.Length)];
        var optFile = rng.Next(3) == 0 ? null : files[rng.Next(files.Length)];
        var optInt = rng.Next(3) == 0 ? (int?) null : rng.Next(5);
        var optLong = rng.Next(3) == 0 ? (long?) null : (rng.Next(5) * 1_000_000_000L);
        var optBool = rng.Next(3) == 0 ? (bool?) null : rng.Next(2) == 0;
        var optCategory = rng.Next(3) == 0 ? (SampleCategory?) null : categoryChoices[rng.Next(categoryChoices.Length)];
        var optTimestamp = rng.Next(3) == 0 ? (DateTimeOffset?) null : timestampChoices[rng.Next(timestampChoices.Length)];
        var optDate = rng.Next(3) == 0 ? (DateOnly?) null : dateChoices[rng.Next(dateChoices.Length)];
        var optGuid = rng.Next(3) == 0 ? (Guid?) null : guidChoices[rng.Next(guidChoices.Length)];
        var optTextHashSource = textChoices[rng.Next(textChoices.Length)];
        var optTextHash = rng.Next(3) == 0 ? (Hash<string>?) null : Hash.Of(optTextHashSource);
        var optBytesHash = rng.Next(3) == 0 ? (Hash<byte[]>?) null : Hash.Of(bytesChoices[rng.Next(bytesChoices.Length)]);
        var optTextFpSource = textChoices[rng.Next(textChoices.Length)];
        var optTextFp = rng.Next(3) == 0 ? (Fingerprint<string>?) null : Fingerprint.Of(optTextFpSource);
        var optBytesFp = rng.Next(3) == 0 ? (Fingerprint<byte[]>?) null : Fingerprint.Of(bytesChoices[rng.Next(bytesChoices.Length)]);

        return new Dictionary<string, object?>(StringComparer.Ordinal)
        {
            ["Id"] = key.Id,
            ["KeyText"] = key.KeyText,
            ["LongVal"] = rng.Next(4) * 10_000_000_000L,
            ["BoolVal"] = rng.Next(2) == 0,
            ["Category"] = categoryChoices[rng.Next(categoryChoices.Length)],
            ["Timestamp"] = timestampChoices[rng.Next(timestampChoices.Length)],
            ["Date"] = dateChoices[rng.Next(dateChoices.Length)],
            ["Token"] = guidChoices[rng.Next(guidChoices.Length)],
            ["TextVal"] = textVal,
            ["BytesVal"] = bytesVal.ToArray(),
            ["FileVal"] = files[rng.Next(files.Length)],
            ["TextHash"] = Hash.Of(textVal),
            ["BytesHash"] = Hash.Of(bytesVal),
            ["TextFp"] = Fingerprint.Of(textVal),
            ["BytesFp"] = Fingerprint.Of(bytesVal),
            ["OptInt"] = optInt,
            ["OptLong"] = optLong,
            ["OptBool"] = optBool,
            ["OptCategory"] = optCategory,
            ["OptTimestamp"] = optTimestamp,
            ["OptDate"] = optDate,
            ["OptToken"] = optGuid,
            ["OptText"] = optText,
            ["OptBytes"] = optBytes?.ToArray(),
            ["OptFile"] = optFile,
            ["OptTextHash"] = optTextHash,
            ["OptBytesHash"] = optBytesHash,
            ["OptTextFp"] = optTextFp,
            ["OptBytesFp"] = optBytesFp,
        };
    }

    private static Dictionary<string, object?> GenerateNoteRow(
        Random rng,
        string key,
        FactFile[] files)
    {
        var texts = TextPool();
        return new Dictionary<string, object?>(StringComparer.Ordinal)
        {
            ["Name"] = key,
            ["Count"] = rng.Next(4),
            ["Body"] = texts[rng.Next(texts.Length)],
            ["Attachment"] = rng.Next(2) == 0 ? null : files[rng.Next(files.Length)],
            ["Tag"] = rng.Next(2) == 0 ? null : texts[rng.Next(texts.Length)],
        };
    }

    private static Dictionary<string, object?> BuildFixedAllTypesRow(
        AllTypesKey key,
        FactFile file,
        bool optNull,
        int variant)
    {
        var text = LongTextVariant(variant);
        var bytes = Encoding.UTF8.GetBytes($"bytes-variant-{variant}-{new string('x', variant * 10)}");
        var timestamp = new DateTimeOffset(
            year: 2026,
            month: 3,
            day: 15,
            hour: 12,
            minute: variant % 60,
            second: 0,
            offset: TimeSpan.FromHours(variant % 5));
        var date = new DateOnly(year: 2026, month: 3, day: 1 + (variant % 20));
        var guids = GuidPool();
        var guid = guids[variant % guids.Length];
        var category = Enum.GetValues<SampleCategory>()[variant % 4];

        return new Dictionary<string, object?>(StringComparer.Ordinal)
        {
            ["Id"] = key.Id,
            ["KeyText"] = key.KeyText,
            ["LongVal"] = 1_000_000_000_000L + variant,
            ["BoolVal"] = variant % 2 == 0,
            ["Category"] = category,
            ["Timestamp"] = timestamp,
            ["Date"] = date,
            ["Token"] = guid,
            ["TextVal"] = text,
            ["BytesVal"] = bytes,
            ["FileVal"] = file,
            ["TextHash"] = Hash.Of(text),
            ["BytesHash"] = Hash.Of(bytes),
            ["TextFp"] = Fingerprint.Of(text),
            ["BytesFp"] = Fingerprint.Of(bytes),
            ["OptInt"] = optNull ? null : variant,
            ["OptLong"] = optNull ? null : 500L + variant,
            ["OptBool"] = optNull ? null : variant % 2 == 1,
            ["OptCategory"] = optNull ? null : category,
            ["OptTimestamp"] = optNull ? null : timestamp,
            ["OptDate"] = optNull ? null : date,
            ["OptToken"] = optNull ? null : guid,
            ["OptText"] = optNull ? null : text,
            ["OptBytes"] = optNull ? null : bytes.ToArray(),
            ["OptFile"] = optNull ? null : file,
            ["OptTextHash"] = optNull ? null : Hash.Of(text),
            ["OptBytesHash"] = optNull ? null : Hash.Of(bytes),
            ["OptTextFp"] = optNull ? null : Fingerprint.Of(text),
            ["OptBytesFp"] = optNull ? null : Fingerprint.Of(bytes),
        };
    }

    private static string LongTextVariant(int variant) =>
        $"variant-{variant}-abcdefghijklmnopqrstuvwxyz-0123456789";

    private static string[] TextPool()
    {
        return
        [
            string.Empty,
            "short",
            new('a', 31),
            new('b', 32),
            "this-text-exceeds-thirty-two-bytes-by-a-comfortable-margin",
            new('é', 16), // 32 UTF-8 bytes
            LongTextVariant(1),
            LongTextVariant(2),
        ];
    }

    private static byte[][] BytesPool()
    {
        return
        [
            [],
            [1, 2, 3],
            Enumerable.Repeat((byte) 0xAB, 31).ToArray(),
            Enumerable.Repeat((byte) 0xCD, 32).ToArray(),
            Enumerable.Range(start: 0, count: 48)
                .Select(static i => (byte) i)
                .ToArray(),
        ];
    }

    private static DateOnly[] DatePool()
    {
        return
        [
            new(year: 2025, month: 1, day: 1),
            new(year: 2026, month: 6, day: 15),
            new(year: 2026, month: 12, day: 31),
        ];
    }

    private static DateTimeOffset[] TimestampPool()
    {
        return
        [
            new(year: 2026, month: 1, day: 1, hour: 0, minute: 0, second: 0, offset: TimeSpan.Zero),
            new(year: 2026, month: 6, day: 15, hour: 14, minute: 30, second: 0, offset: TimeSpan.FromHours(2)),
            new(year: 2026, month: 6, day: 15, hour: 7, minute: 30, second: 0, offset: TimeSpan.FromHours(-5)),
            new(year: 2026, month: 12, day: 20, hour: 23, minute: 59, second: 59, offset: TimeSpan.Zero),
        ];
    }

    private static Guid[] GuidPool()
    {
        return
        [
            Guid.Parse("11111111-1111-1111-1111-111111111111"),
            Guid.Parse("22222222-2222-2222-2222-222222222222"),
            Guid.Parse("33333333-3333-3333-3333-333333333333"),
            Guid.Parse("44444444-4444-4444-4444-444444444444"),
        ];
    }

    private readonly record struct FilterPair(Filter Real, ModelFilter Model);

    private static FilterPair BuildRandomAllTypesFilter(
        Random rng,
        TestHarness env,
        AllTypesKey[] keyPool,
        FactFile[] files,
        int depth = 0)
    {
        if (depth < 2 && rng.Next(100) < 15)
        {
            var negated = BuildRandomAllTypesFilter(rng, env, keyPool, files, depth + 1);
            return new FilterPair(Real: !negated.Real, Model: ModelFilter.Not(negated.Model));
        }
        if (depth < 2 && rng.Next(100) < 45)
        {
            var left = BuildRandomAllTypesFilter(rng, env, keyPool, files, depth + 1);
            var right = BuildRandomAllTypesFilter(rng, env, keyPool, files, depth + 1);
            if (rng.Next(2) == 0)
            {
                return new FilterPair(
                    Real: left.Real & right.Real,
                    Model: ModelFilter.And(left: left.Model, right: right.Model));
            }
            return new FilterPair(
                Real: left.Real | right.Real,
                Model: ModelFilter.Or(left: left.Model, right: right.Model));
        }

        var texts = TextPool();
        var bytes = BytesPool();
        var timestamps = TimestampPool();
        var dates = DatePool();
        var guids = GuidPool();
        var categories = Enum.GetValues<SampleCategory>();

        switch (rng.Next(22))
        {
            case 0:
                {
                    var value = keyPool[rng.Next(keyPool.Length)].Id;
                    var real = env.AllTypesId.EqualTo(value);
                    var model = ModelFilter.EqualsValue("Id", value);
                    return new FilterPair(real, model);
                }
            case 1:
                {
                    var value = keyPool[rng.Next(keyPool.Length)].KeyText;
                    var real = env.AllTypesKeyText.EqualTo(value);
                    var model = ModelFilter.EqualsValue("KeyText", value);
                    return new FilterPair(real, model);
                }
            case 2:
                {
                    var value = texts[rng.Next(texts.Length)];
                    var real = env.AllTypesTextVal.EqualTo(value);
                    var model = ModelFilter.EqualsValue("TextVal", value);
                    return new FilterPair(real, model);
                }
            case 3:
                {
                    var value = bytes[rng.Next(bytes.Length)];
                    var real = env.AllTypesBytesVal.EqualTo(value);
                    var model = ModelFilter.EqualsValue("BytesVal", value);
                    return new FilterPair(real, model);
                }
            case 4:
                {
                    var hash = files[rng.Next(files.Length)].Hash;
                    var real = env.AllTypesFileVal.EqualTo(hash);
                    var model = ModelFilter.EqualsValue("FileVal", hash);
                    return new FilterPair(real, model);
                }
            case 5:
                return new FilterPair(env.AllTypesOptInt.IsMissing(), ModelFilter.IsMissing("OptInt"));
            case 6:
                return new FilterPair(env.AllTypesOptText.IsMissing(), ModelFilter.IsMissing("OptText"));
            case 7:
                return new FilterPair(env.AllTypesOptBytes.IsMissing(), ModelFilter.IsMissing("OptBytes"));
            case 8:
                return new FilterPair(env.AllTypesOptFile.IsMissing(), ModelFilter.IsMissing("OptFile"));
            case 9:
                {
                    var value = rng.Next(5);
                    var real = env.AllTypesOptInt.EqualTo(value);
                    var model = ModelFilter.EqualsValue("OptInt", value);
                    return new FilterPair(real, model);
                }
            case 10:
                {
                    var value = categories[rng.Next(categories.Length)];
                    var real = env.AllTypesCategory.EqualTo(value);
                    var model = ModelFilter.EqualsValue("Category", value);
                    return new FilterPair(real, model);
                }
            case 11:
                {
                    var value = timestamps[rng.Next(timestamps.Length)];
                    var real = env.AllTypesTimestamp.EqualTo(value);
                    var model = ModelFilter.EqualsValue("Timestamp", value);
                    return new FilterPair(real, model);
                }
            case 12:
                {
                    var value = dates[rng.Next(dates.Length)];
                    var real = env.AllTypesDate.EqualTo(value);
                    var model = ModelFilter.EqualsValue("Date", value);
                    return new FilterPair(real, model);
                }
            case 13:
                {
                    var value = guids[rng.Next(guids.Length)];
                    var real = env.AllTypesToken.EqualTo(value);
                    var model = ModelFilter.EqualsValue("Token", value);
                    return new FilterPair(real, model);
                }
            case 14:
                {
                    var value = rng.Next(4) * 10_000_000_000L;
                    var real = env.AllTypesLongVal.EqualTo(value);
                    var model = ModelFilter.EqualsValue("LongVal", value);
                    return new FilterPair(real, model);
                }
            case 15:
                {
                    var value = rng.Next(2) == 0;
                    var real = env.AllTypesBoolVal.EqualTo(value);
                    var model = ModelFilter.EqualsValue("BoolVal", value);
                    return new FilterPair(real, model);
                }
            case 16:
                {
                    var text = texts[rng.Next(texts.Length)];
                    var value = Hash.Of(text);
                    var real = env.AllTypesTextHash.EqualTo(value);
                    var model = ModelFilter.EqualsValue("TextHash", value);
                    return new FilterPair(real, model);
                }
            case 17:
                {
                    var payload = bytes[rng.Next(bytes.Length)];
                    var value = Hash.Of(payload);
                    var real = env.AllTypesBytesHash.EqualTo(value);
                    var model = ModelFilter.EqualsValue("BytesHash", value);
                    return new FilterPair(real, model);
                }
            case 18:
                {
                    var text = texts[rng.Next(texts.Length)];
                    var value = Fingerprint.Of(text);
                    var real = env.AllTypesTextFp.EqualTo(value);
                    var model = ModelFilter.EqualsValue("TextFp", value);
                    return new FilterPair(real, model);
                }
            case 19:
                {
                    var payload = bytes[rng.Next(bytes.Length)];
                    var value = Fingerprint.Of(payload);
                    var real = env.AllTypesBytesFp.EqualTo(value);
                    var model = ModelFilter.EqualsValue("BytesFp", value);
                    return new FilterPair(real, model);
                }
            case 20:
                {
                    var value = dates[rng.Next(dates.Length)];
                    var real = env.AllTypesOptDate.EqualTo(value);
                    var model = ModelFilter.EqualsValue("OptDate", value);
                    return new FilterPair(real, model);
                }
            default:
                {
                    var text = texts[rng.Next(texts.Length)];
                    var value = Hash.Of(text);
                    var real = env.AllTypesOptTextHash.EqualTo(value);
                    var model = ModelFilter.EqualsValue("OptTextHash", value);
                    return new FilterPair(real, model);
                }
        }
    }

    private static FilterPair BuildRandomNoteFilter(
        Random rng,
        TestHarness env,
        string[] keyPool,
        FactFile[] files,
        int depth = 0)
    {
        if (depth < 2 && rng.Next(100) < 40)
        {
            var left = BuildRandomNoteFilter(rng, env, keyPool, files, depth + 1);
            var right = BuildRandomNoteFilter(rng, env, keyPool, files, depth + 1);
            if (rng.Next(2) == 0)
            {
                return new FilterPair(
                    Real: left.Real & right.Real,
                    Model: ModelFilter.And(left: left.Model, right: right.Model));
            }
            return new FilterPair(
                Real: left.Real | right.Real,
                Model: ModelFilter.Or(left: left.Model, right: right.Model));
        }

        var texts = TextPool();
        switch (rng.Next(6))
        {
            case 0:
                {
                    var value = keyPool[rng.Next(keyPool.Length)];
                    var real = env.NoteName.EqualTo(value);
                    var model = ModelFilter.EqualsValue("Name", value);
                    return new FilterPair(real, model);
                }
            case 1:
                {
                    var value = rng.Next(4);
                    var real = env.NoteCount.EqualTo(value);
                    var model = ModelFilter.EqualsValue("Count", value);
                    return new FilterPair(real, model);
                }
            case 2:
                {
                    var value = texts[rng.Next(texts.Length)];
                    var real = env.NoteBody.EqualTo(value);
                    var model = ModelFilter.EqualsValue("Body", value);
                    return new FilterPair(real, model);
                }
            case 3:
                return new FilterPair(env.NoteAttachment.IsMissing(), ModelFilter.IsMissing("Attachment"));
            case 4:
                {
                    var hash = files[rng.Next(files.Length)].Hash;
                    var real = env.NoteAttachment.EqualTo(hash);
                    var model = ModelFilter.EqualsValue("Attachment", hash);
                    return new FilterPair(real, model);
                }
            default:
                return new FilterPair(env.NoteTag.IsMissing(), ModelFilter.IsMissing("Tag"));
        }
    }

    private readonly record struct AllTypesKey(int Id, string KeyText)
    {
        internal Dictionary<string, object?> ToModelKey()
        {
            return new Dictionary<string, object?>(StringComparer.Ordinal)
            {
                ["Id"] = Id,
                ["KeyText"] = KeyText,
            };
        }
    }

    private readonly record struct PartitionSpec(string Tenant, int Shard)
    {
        internal Dictionary<string, object?> ToModelKey()
        {
            return new Dictionary<string, object?>(StringComparer.Ordinal)
            {
                ["Tenant"] = Tenant,
                ["Shard"] = Shard,
            };
        }
    }

    private sealed class PartitionPair(Partition real, ModelPartition model)
    {
        internal Partition Real { get; } = real;
        internal ModelPartition Model { get; } = model;
    }

    private sealed class TestHarness : IDisposable
    {
        private readonly string _rootDir;
        private readonly string _dbPath;
        private readonly string _assetsDir;
        private readonly string _extrasDir;
        private readonly List<Partition> _openedPartitions = [];
        private FactsEngine _engine = null!;
        private int _mtimeCounter;

        private TestHarness(string rootDir)
        {
            _rootDir = rootDir;
            _dbPath = Path.Combine(rootDir, "differential.db");
            _assetsDir = Path.Combine(rootDir, "assets");
            _extrasDir = Path.Combine(rootDir, "extras");
            Directory.CreateDirectory(_assetsDir);
            Directory.CreateDirectory(_extrasDir);

            PartitionSpecs =
            [
                new("alpha", 1),
                new("alpha", 2),
                new("beta", 1),
            ];

            Model = new ReferenceModel(BuildModelSchema());
        }

        internal PartitionSpec[] PartitionSpecs { get; }
        internal ReferenceModel Model { get; }

        // Real engine schema handles (rebuilt whenever the engine is reopened).
        internal InputFolder AssetsFolder { get; private set; } = null!;
        internal InputFolder ExtrasFolder { get; private set; } = null!;
        internal PartitionKey Pk { get; private set; }
        internal PropertyId<string> PkTenant { get; private set; }
        internal PropertyId<int> PkShard { get; private set; }

        internal FactKind AllTypesKind { get; private set; }
        internal PropertyId<int> AllTypesId { get; private set; }
        internal PropertyId<string> AllTypesKeyText { get; private set; }
        internal PropertyId<long> AllTypesLongVal { get; private set; }
        internal PropertyId<bool> AllTypesBoolVal { get; private set; }
        internal PropertyId<SampleCategory> AllTypesCategory { get; private set; }
        internal PropertyId<DateTimeOffset> AllTypesTimestamp { get; private set; }
        internal PropertyId<DateOnly> AllTypesDate { get; private set; }
        internal PropertyId<Guid> AllTypesToken { get; private set; }
        internal PropertyId<string> AllTypesTextVal { get; private set; }
        internal PropertyId<byte[]> AllTypesBytesVal { get; private set; }
        internal PropertyId<FactFile> AllTypesFileVal { get; private set; }
        internal PropertyId<Hash<string>> AllTypesTextHash { get; private set; }
        internal PropertyId<Hash<byte[]>> AllTypesBytesHash { get; private set; }
        internal PropertyId<Fingerprint<string>> AllTypesTextFp { get; private set; }
        internal PropertyId<Fingerprint<byte[]>> AllTypesBytesFp { get; private set; }

        internal OptionalPropertyId<int> AllTypesOptInt { get; private set; }
        internal OptionalPropertyId<long> AllTypesOptLong { get; private set; }
        internal OptionalPropertyId<bool> AllTypesOptBool { get; private set; }
        internal OptionalPropertyId<SampleCategory> AllTypesOptCategory { get; private set; }
        internal OptionalPropertyId<DateTimeOffset> AllTypesOptTimestamp { get; private set; }
        internal OptionalPropertyId<DateOnly> AllTypesOptDate { get; private set; }
        internal OptionalPropertyId<Guid> AllTypesOptToken { get; private set; }
        internal OptionalPropertyId<string> AllTypesOptText { get; private set; }
        internal OptionalPropertyId<byte[]> AllTypesOptBytes { get; private set; }
        internal OptionalPropertyId<FactFile> AllTypesOptFile { get; private set; }
        internal OptionalPropertyId<Hash<string>> AllTypesOptTextHash { get; private set; }
        internal OptionalPropertyId<Hash<byte[]>> AllTypesOptBytesHash { get; private set; }
        internal OptionalPropertyId<Fingerprint<string>> AllTypesOptTextFp { get; private set; }
        internal OptionalPropertyId<Fingerprint<byte[]>> AllTypesOptBytesFp { get; private set; }

        internal FactKind NoteKind { get; private set; }
        internal PropertyId<string> NoteName { get; private set; }
        internal PropertyId<int> NoteCount { get; private set; }
        internal PropertyId<string> NoteBody { get; private set; }
        internal OptionalPropertyId<FactFile> NoteAttachment { get; private set; }
        internal OptionalPropertyId<string> NoteTag { get; private set; }

        internal static async Task<TestHarness> Create(CancellationToken ct)
        {
            var runDirName = $"factslib-diff-{Guid.NewGuid():N}";
            var root = Path.Combine(path1: TempFolder.TempRoot, path2: runDirName);
            Directory.CreateDirectory(root);
            var harness = new TestHarness(root);
            await harness.OpenEngine(ct);
            return harness;
        }

        internal async Task ReopenDatabase(CancellationToken ct)
        {
            foreach (var p in _openedPartitions)
            {
                await p.DisposeAsync();
            }
            _openedPartitions.Clear();
            await _engine.DisposeAsync();
            await OpenEngine(ct);
        }

        internal async Task<PartitionPair> OpenPartition(
            PartitionSpec spec,
            PartitionMode mode,
            CancellationToken ct)
        {
            var keyBuilder = Pk.NewKey()
                .Set(PkTenant, spec.Tenant)
                .Set(PkShard, spec.Shard);
            var options = new PartitionOptions
            {
                Mode = mode,
            };
            options.InputFolders[AssetsFolder] = _assetsDir;
            options.InputFolders[ExtrasFolder] = _extrasDir;
            var real = await _engine.OpenPartition(keyBuilder, options, ct);
            _openedPartitions.Add(real);

            var folderMap = new Dictionary<string, string?>(StringComparer.Ordinal)
            {
                ["assets"] = _assetsDir,
                ["extras"] = _extrasDir,
            };
            var model = Model.OpenPartition(spec.ToModelKey(), mode, folderMap);
            return new PartitionPair(real, model);
        }

        internal FactFile[] SeedFiles()
        {
            var a1 = WriteFile(dir: _assetsDir, relPath: "a1.bin", "asset-one"u8.ToArray());
            var a2 = WriteFile(dir: _assetsDir, relPath: "sub/a2.bin", "asset-two-longer-content"u8.ToArray());
            var e1 = WriteFile(dir: _extrasDir, relPath: "e1.bin", "extra-one"u8.ToArray());
            var e2 = WriteFile(dir: _extrasDir, relPath: "e2.bin", "asset-one"u8.ToArray()); // Same hash as a1, different folder/path!
            var baseTime = new DateTimeOffset(
                year: 2026,
                month: 2,
                day: 1,
                hour: 10,
                minute: 0,
                second: 0,
                offset: TimeSpan.Zero);
            var hashA1 = Hash.Of(a1);
            var hashA2 = Hash.Of(a2);
            var hashE1 = Hash.Of(e1);
            var hashE2 = Hash.Of(e2);
            return
            [
                SampleFile.New(AssetsFolder, "a1.bin", a1.Length, baseTime, hashA1),
                SampleFile.New(AssetsFolder, "sub/a2.bin", a2.Length, baseTime.AddMinutes(1), hashA2),
                SampleFile.New(ExtrasFolder, "e1.bin", e1.Length, baseTime.AddMinutes(2), hashE1),
                SampleFile.New(ExtrasFolder, "e2.bin", e2.Length, baseTime.AddMinutes(3), hashE2),
            ];
        }

        internal async Task<FactFile> TouchFileMtime(
            PartitionPair pair,
            FactFile existing,
            CancellationToken ct)
        {
            var folderDir = existing.Folder!.Name == "assets" ? _assetsDir : _extrasDir;
            var fullPath = Path.Combine(path1: folderDir, path2: existing.Path);
            _mtimeCounter++;
            var baseTime = new DateTimeOffset(
                year: 2026,
                month: 5,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
                offset: TimeSpan.Zero);
            var newTime = baseTime.AddSeconds(_mtimeCounter * 10);
            File.SetLastWriteTimeUtc(fullPath, newTime.UtcDateTime);
            var folder = existing.Folder.Name == "assets" ? AssetsFolder : ExtrasFolder;
            return await pair.Real.InputFile(folder, existing.Path, ct);
        }

        internal void RecordAllTypes(
            ChangeSet realCs,
            ModelChangeSet modelCs,
            Dictionary<string, object?> row,
            string note)
        {
            realCs.Record(BuildAllTypesFact(row), note);
            modelCs.Record(kindName: "AllTypes", row, note: note);
        }

        internal void RecordAllTypesRange(
            ChangeSet realCs,
            ModelChangeSet modelCs,
            List<Dictionary<string, object?>> rows,
            string note)
        {
            realCs.RecordRange(rows.Select(BuildAllTypesFact), note);
            modelCs.RecordRange(kindName: "AllTypes", rows, note: note);
        }

        internal void RetractAllTypes(
            ChangeSet realCs,
            ModelChangeSet modelCs,
            AllTypesKey key,
            string note)
        {
            realCs.Retract(BuildAllTypesKey(key), note);
            modelCs.Retract(kindName: "AllTypes", key.ToModelKey(), note: note);
        }

        internal void RetractAllTypesRange(
            ChangeSet realCs,
            ModelChangeSet modelCs,
            List<AllTypesKey> keys,
            string note)
        {
            realCs.RetractRange(keys.Select(BuildAllTypesKey), note);
            var modelKeys = keys.Select(static k => (IReadOnlyDictionary<string, object?>) k.ToModelKey());
            modelCs.RetractRange(kindName: "AllTypes", modelKeys, note: note);
        }

        internal void RescanAllTypes(
            ChangeSet realCs,
            ModelChangeSet modelCs,
            List<Dictionary<string, object?>> rows,
            string note)
        {
            realCs.Rescan(AllTypesKind, rows.Select(BuildAllTypesFact), note);
            modelCs.Rescan(kindName: "AllTypes", rows, note: note);
        }

        internal void RecordNote(
            ChangeSet realCs,
            ModelChangeSet modelCs,
            Dictionary<string, object?> row,
            string note)
        {
            realCs.Record(BuildNoteFact(row), note);
            modelCs.Record(kindName: "Notes", row, note: note);
        }

        internal void RetractNote(
            ChangeSet realCs,
            ModelChangeSet modelCs,
            string name,
            string note)
        {
            var key = NoteKind.NewKey()
                .Set(NoteName, name);
            realCs.Retract(key, note);
            var modelKey = new Dictionary<string, object?>(StringComparer.Ordinal)
            {
                ["Name"] = name,
            };
            modelCs.Retract(kindName: "Notes", modelKey, note: note);
        }

        internal void RescanNotes(
            ChangeSet realCs,
            ModelChangeSet modelCs,
            List<Dictionary<string, object?>> rows,
            string note)
        {
            realCs.Rescan(NoteKind, rows.Select(BuildNoteFact), note);
            modelCs.Rescan(kindName: "Notes", rows, note: note);
        }

        internal async Task AssertAllCurrentEqual(PartitionPair pair, CancellationToken ct)
        {
            var realAll = new List<string>();
            await using var matchingRows = pair.Real.QueryAllCurrent(AllTypesKind, ct);
            await foreach (var row in matchingRows)
            {
                var read = ReadAllTypesRow(row);
                realAll.Add(FormatRow(read));
            }
            var modelAll = pair.Model.QueryAllCurrent("AllTypes")
                .Select(static f => FormatRow(f.Values))
                .ToList();
            AssertCanonicalSetEqual(expected: modelAll, actual: realAll, "AllTypes.QueryAllCurrent");

            var realNotes = new List<string>();
            await using var found = pair.Real.QueryAllCurrent(NoteKind, ct);
            await foreach (var row in found)
            {
                var read = ReadNoteRow(row);
                realNotes.Add(FormatRow(read));
            }
            var modelNotes = pair.Model.QueryAllCurrent("Notes")
                .Select(static f => FormatRow(f.Values))
                .ToList();
            AssertCanonicalSetEqual(expected: modelNotes, actual: realNotes, "Notes.QueryAllCurrent");
        }

        internal async Task AssertAllTypesQueryEqual(
            PartitionPair pair,
            Filter realFilter,
            ModelFilter modelFilter,
            CancellationToken ct)
        {
            var realRows = new List<string>();
            await using var currentRows = pair.Real.QueryCurrent(AllTypesKind, realFilter, ct);
            await foreach (var row in currentRows)
            {
                var read = ReadAllTypesRow(row);
                realRows.Add(FormatRow(read));
            }
            var modelRows = pair.Model.QueryCurrent("AllTypes", modelFilter)
                .Select(static f => FormatRow(f.Values))
                .ToList();
            AssertCanonicalSetEqual(expected: modelRows, actual: realRows, "AllTypes.QueryCurrent");
        }

        internal async Task AssertNoteQueryEqual(
            PartitionPair pair,
            Filter realFilter,
            ModelFilter modelFilter,
            CancellationToken ct)
        {
            var realRows = new List<string>();
            await using var savedRows = pair.Real.QueryCurrent(NoteKind, realFilter, ct);
            await foreach (var row in savedRows)
            {
                var read = ReadNoteRow(row);
                realRows.Add(FormatRow(read));
            }
            var modelRows = pair.Model.QueryCurrent("Notes", modelFilter)
                .Select(static f => FormatRow(f.Values))
                .ToList();
            AssertCanonicalSetEqual(expected: modelRows, actual: realRows, "Notes.QueryCurrent");
        }

        private async Task OpenEngine(CancellationToken ct)
        {
            var builder = new FactsBuilder();
            AssetsFolder = builder.InputFolder("assets");
            ExtrasFolder = builder.InputFolder("extras");

            var partitionKey = builder.AddPartitionKey();
            Pk = partitionKey;
            PkTenant = partitionKey.AddProperty<string>("Tenant");
            PkShard = partitionKey.AddProperty<int>("Shard");

            var allTypes = builder.AddKind("AllTypes");
            AllTypesKind = allTypes;
            AllTypesId = allTypes.AddProperty<int>("Id", PropertyFlags.Key);
            AllTypesKeyText = allTypes.AddProperty<string>("KeyText", PropertyFlags.Key);
            AllTypesLongVal = allTypes.AddProperty<long>("LongVal");
            AllTypesBoolVal = allTypes.AddProperty<bool>("BoolVal");
            AllTypesCategory = allTypes.AddProperty<SampleCategory>("Category");
            AllTypesTimestamp = allTypes.AddProperty<DateTimeOffset>("Timestamp");
            AllTypesDate = allTypes.AddProperty<DateOnly>("Date");
            AllTypesToken = allTypes.AddProperty<Guid>("Token");
            AllTypesTextVal = allTypes.AddProperty<string>("TextVal");
            AllTypesBytesVal = allTypes.AddProperty<byte[]>("BytesVal");
            AllTypesFileVal = allTypes.AddProperty<FactFile>("FileVal");
            AllTypesTextHash = allTypes.AddProperty<Hash<string>>("TextHash");
            AllTypesBytesHash = allTypes.AddProperty<Hash<byte[]>>("BytesHash");
            AllTypesTextFp = allTypes.AddProperty<Fingerprint<string>>("TextFp");
            AllTypesBytesFp = allTypes.AddProperty<Fingerprint<byte[]>>("BytesFp");

            AllTypesOptInt = allTypes.AddOptionalProperty<int>("OptInt");
            AllTypesOptLong = allTypes.AddOptionalProperty<long>("OptLong");
            AllTypesOptBool = allTypes.AddOptionalProperty<bool>("OptBool");
            AllTypesOptCategory = allTypes.AddOptionalProperty<SampleCategory>("OptCategory");
            AllTypesOptTimestamp = allTypes.AddOptionalProperty<DateTimeOffset>("OptTimestamp");
            AllTypesOptDate = allTypes.AddOptionalProperty<DateOnly>("OptDate");
            AllTypesOptToken = allTypes.AddOptionalProperty<Guid>("OptToken");
            AllTypesOptText = allTypes.AddOptionalProperty<string>("OptText");
            AllTypesOptBytes = allTypes.AddOptionalProperty<byte[]>("OptBytes");
            AllTypesOptFile = allTypes.AddOptionalProperty<FactFile>("OptFile");
            AllTypesOptTextHash = allTypes.AddOptionalProperty<Hash<string>>("OptTextHash");
            AllTypesOptBytesHash = allTypes.AddOptionalProperty<Hash<byte[]>>("OptBytesHash");
            AllTypesOptTextFp = allTypes.AddOptionalProperty<Fingerprint<string>>("OptTextFp");
            AllTypesOptBytesFp = allTypes.AddOptionalProperty<Fingerprint<byte[]>>("OptBytesFp");

            var notes = builder.AddKind("Notes");
            NoteKind = notes;
            NoteName = notes.AddProperty<string>("Name", PropertyFlags.Key);
            NoteCount = notes.AddProperty<int>("Count");
            NoteBody = notes.AddProperty<string>("Body");
            NoteAttachment = notes.AddOptionalProperty<FactFile>("Attachment");
            NoteTag = notes.AddOptionalProperty<string>("Tag");

            _engine = await builder.Open($"Data Source={_dbPath}", TestHandlers.Migrate, ct);
        }

        private FactsFact BuildAllTypesFact(Dictionary<string, object?> row)
        {
            var file = (FactFile) row["FileVal"]!;
            var remappedFile = RemapFile(file);
            var optFile = row["OptFile"] is FactFile of ? RemapFile(of) : null;

            return AllTypesKind.NewFact()
                .Set(AllTypesId, (int) row["Id"]!)
                .Set(AllTypesKeyText, (string) row["KeyText"]!)
                .Set(AllTypesLongVal, (long) row["LongVal"]!)
                .Set(AllTypesBoolVal, (bool) row["BoolVal"]!)
                .Set(AllTypesCategory, (SampleCategory) row["Category"]!)
                .Set(AllTypesTimestamp, (DateTimeOffset) row["Timestamp"]!)
                .Set(AllTypesDate, (DateOnly) row["Date"]!)
                .Set(AllTypesToken, (Guid) row["Token"]!)
                .Set(AllTypesTextVal, (string) row["TextVal"]!)
                .Set(AllTypesBytesVal, (byte[]) row["BytesVal"]!)
                .Set(AllTypesFileVal, remappedFile)
                .Set(AllTypesTextHash, (Hash<string>) row["TextHash"]!)
                .Set(AllTypesBytesHash, (Hash<byte[]>) row["BytesHash"]!)
                .Set(AllTypesTextFp, (Fingerprint<string>) row["TextFp"]!)
                .Set(AllTypesBytesFp, (Fingerprint<byte[]>) row["BytesFp"]!)
                .Set(AllTypesOptInt, (int?) row["OptInt"])
                .Set(AllTypesOptLong, (long?) row["OptLong"])
                .Set(AllTypesOptBool, (bool?) row["OptBool"])
                .Set(AllTypesOptCategory, (SampleCategory?) row["OptCategory"])
                .Set(AllTypesOptTimestamp, (DateTimeOffset?) row["OptTimestamp"])
                .Set(AllTypesOptDate, (DateOnly?) row["OptDate"])
                .Set(AllTypesOptToken, (Guid?) row["OptToken"])
                .Set(AllTypesOptText, (string?) row["OptText"])
                .Set(AllTypesOptBytes, (byte[]?) row["OptBytes"])
                .Set(AllTypesOptFile, optFile)
                .Set(AllTypesOptTextHash, (Hash<string>?) row["OptTextHash"])
                .Set(AllTypesOptBytesHash, (Hash<byte[]>?) row["OptBytesHash"])
                .Set(AllTypesOptTextFp, (Fingerprint<string>?) row["OptTextFp"])
                .Set(AllTypesOptBytesFp, (Fingerprint<byte[]>?) row["OptBytesFp"]);
        }

        private FactKeyBuilder BuildAllTypesKey(AllTypesKey key)
        {
            return AllTypesKind.NewKey()
                .Set(AllTypesId, key.Id)
                .Set(AllTypesKeyText, key.KeyText);
        }

        private FactsFact BuildNoteFact(Dictionary<string, object?> row)
        {
            var attachment = row["Attachment"] is FactFile f ? RemapFile(f) : null;
            return NoteKind.NewFact()
                .Set(NoteName, (string) row["Name"]!)
                .Set(NoteCount, (int) row["Count"]!)
                .Set(NoteBody, (string) row["Body"]!)
                .Set(NoteAttachment, attachment)
                .Set(NoteTag, (string?) row["Tag"]);
        }

        private FactFile RemapFile(FactFile file)
        {
            var folder = file.Folder!.Name == "assets" ? AssetsFolder : ExtrasFolder;
            return SampleFile.New(folder, file.Path, file.Size, file.ModifiedAt, file.Hash);
        }

        private Dictionary<string, object?> ReadAllTypesRow(Accessor row)
        {
            return new Dictionary<string, object?>(StringComparer.Ordinal)
            {
                ["Id"] = row.GetValue(AllTypesId),
                ["KeyText"] = row.GetValue(AllTypesKeyText),
                ["LongVal"] = row.GetValue(AllTypesLongVal),
                ["BoolVal"] = row.GetValue(AllTypesBoolVal),
                ["Category"] = row.GetValue(AllTypesCategory),
                ["Timestamp"] = row.GetValue(AllTypesTimestamp),
                ["Date"] = row.GetValue(AllTypesDate),
                ["Token"] = row.GetValue(AllTypesToken),
                ["TextVal"] = row.GetValue(AllTypesTextVal),
                ["BytesVal"] = row.GetValue(AllTypesBytesVal),
                ["FileVal"] = row.GetValue(AllTypesFileVal),
                ["TextHash"] = row.GetValue(AllTypesTextHash),
                ["BytesHash"] = row.GetValue(AllTypesBytesHash),
                ["TextFp"] = row.GetValue(AllTypesTextFp),
                ["BytesFp"] = row.GetValue(AllTypesBytesFp),
                ["OptInt"] = row.GetAccessor(AllTypesOptInt)?.GetValue(),
                ["OptLong"] = row.GetAccessor(AllTypesOptLong)?.GetValue(),
                ["OptBool"] = row.GetAccessor(AllTypesOptBool)?.GetValue(),
                ["OptCategory"] = row.GetAccessor(AllTypesOptCategory)?.GetValue(),
                ["OptTimestamp"] = row.GetAccessor(AllTypesOptTimestamp)?.GetValue(),
                ["OptDate"] = row.GetAccessor(AllTypesOptDate)?.GetValue(),
                ["OptToken"] = row.GetAccessor(AllTypesOptToken)?.GetValue(),
                ["OptText"] = row.GetAccessor(AllTypesOptText)?.GetValue(),
                ["OptBytes"] = row.GetAccessor(AllTypesOptBytes)?.GetValue(),
                ["OptFile"] = row.GetAccessor(AllTypesOptFile)?.GetValue(),
                ["OptTextHash"] = row.GetAccessor(AllTypesOptTextHash)?.GetValue(),
                ["OptBytesHash"] = row.GetAccessor(AllTypesOptBytesHash)?.GetValue(),
                ["OptTextFp"] = row.GetAccessor(AllTypesOptTextFp)?.GetValue(),
                ["OptBytesFp"] = row.GetAccessor(AllTypesOptBytesFp)?.GetValue(),
            };
        }

        private Dictionary<string, object?> ReadNoteRow(Accessor row)
        {
            return new Dictionary<string, object?>(StringComparer.Ordinal)
            {
                ["Name"] = row.GetValue(NoteName),
                ["Count"] = row.GetValue(NoteCount),
                ["Body"] = row.GetValue(NoteBody),
                ["Attachment"] = row.GetAccessor(NoteAttachment)?.GetValue(),
                ["Tag"] = row.GetAccessor(NoteTag)?.GetValue(),
            };
        }

        private static ModelSchema BuildModelSchema()
        {
            var allTypesProps = new ModelPropertySpec[]
            {
                new("Id", typeof(int), PropertyFlags.Key, IsOptional: false),
                new("KeyText", typeof(string), PropertyFlags.Key, IsOptional: false),
                new("LongVal", typeof(long), PropertyFlags.None, IsOptional: false),
                new("BoolVal", typeof(bool), PropertyFlags.None, IsOptional: false),
                new("Category", typeof(SampleCategory), PropertyFlags.None, IsOptional: false),
                new("Timestamp", typeof(DateTimeOffset), PropertyFlags.None, IsOptional: false),
                new("Date", typeof(DateOnly), PropertyFlags.None, IsOptional: false),
                new("Token", typeof(Guid), PropertyFlags.None, IsOptional: false),
                new("TextVal", typeof(string), PropertyFlags.None, IsOptional: false),
                new("BytesVal", typeof(byte[]), PropertyFlags.None, IsOptional: false),
                new("FileVal", typeof(FactFile), PropertyFlags.None, IsOptional: false),
                new("TextHash", typeof(Hash<string>), PropertyFlags.None, IsOptional: false),
                new("BytesHash", typeof(Hash<byte[]>), PropertyFlags.None, IsOptional: false),
                new("TextFp", typeof(Fingerprint<string>), PropertyFlags.None, IsOptional: false),
                new("BytesFp", typeof(Fingerprint<byte[]>), PropertyFlags.None, IsOptional: false),
                new("OptInt", typeof(int), PropertyFlags.None, IsOptional: true),
                new("OptLong", typeof(long), PropertyFlags.None, IsOptional: true),
                new("OptBool", typeof(bool), PropertyFlags.None, IsOptional: true),
                new("OptCategory", typeof(SampleCategory), PropertyFlags.None, IsOptional: true),
                new("OptTimestamp", typeof(DateTimeOffset), PropertyFlags.None, IsOptional: true),
                new("OptDate", typeof(DateOnly), PropertyFlags.None, IsOptional: true),
                new("OptToken", typeof(Guid), PropertyFlags.None, IsOptional: true),
                new("OptText", typeof(string), PropertyFlags.None, IsOptional: true),
                new("OptBytes", typeof(byte[]), PropertyFlags.None, IsOptional: true),
                new("OptFile", typeof(FactFile), PropertyFlags.None, IsOptional: true),
                new("OptTextHash", typeof(Hash<string>), PropertyFlags.None, IsOptional: true),
                new("OptBytesHash", typeof(Hash<byte[]>), PropertyFlags.None, IsOptional: true),
                new("OptTextFp", typeof(Fingerprint<string>), PropertyFlags.None, IsOptional: true),
                new("OptBytesFp", typeof(Fingerprint<byte[]>), PropertyFlags.None, IsOptional: true),
            };

            var noteProps = new ModelPropertySpec[]
            {
                new("Name", typeof(string), PropertyFlags.Key, IsOptional: false),
                new("Count", typeof(int), PropertyFlags.None, IsOptional: false),
                new("Body", typeof(string), PropertyFlags.None, IsOptional: false),
                new("Attachment", typeof(FactFile), PropertyFlags.None, IsOptional: true),
                new("Tag", typeof(string), PropertyFlags.None, IsOptional: true),
            };

            return new ModelSchema(
                inputFolders: ["assets", "extras"],
                partitionKeyProperties:
                [
                    new("Tenant", typeof(string), PropertyFlags.Key, IsOptional: false),
                    new("Shard", typeof(int), PropertyFlags.Key, IsOptional: false),
                ],
                kinds:
                [
                    new("AllTypes", allTypesProps),
                    new("Notes", noteProps),
                ]);
        }

        private static byte[] WriteFile(string dir, string relPath, byte[] bytes)
        {
            var fullPath = Path.Combine(path1: dir, path2: relPath);
            var parentDir = Path.GetDirectoryName(fullPath)!;
            Directory.CreateDirectory(parentDir);
            File.WriteAllBytes(fullPath, bytes);
            return bytes;
        }

        internal static void AssertCanonicalSetEqual(
            List<string> expected,
            List<string> actual,
            string label)
        {
            expected.Sort(StringComparer.Ordinal);
            actual.Sort(StringComparer.Ordinal);
            if (!expected.SequenceEqual(actual, StringComparer.Ordinal))
            {
                var expText = string.Join(separator: "\n  ", values: expected);
                var actText = string.Join(separator: "\n  ", values: actual);
                Assert.Fail($"{label} mismatch.\nExpected ({expected.Count}):\n  {expText}\nActual ({actual.Count}):\n  {actText}");
            }
        }

        internal static string FormatRow(IReadOnlyDictionary<string, object?> row)
        {
            var sb = new StringBuilder();
            foreach (var name in row.Keys.OrderBy(static k => k, StringComparer.Ordinal))
            {
                var formatted = FormatValue(row[name]);
                sb.Append(name)
                    .Append('=')
                    .Append(formatted)
                    .Append(';');
            }
            return sb.ToString();
        }

        private static string FormatValue(object? value)
        {
            return value switch
            {
                null => "<null>",
                string s => $"str({Convert.ToHexStringLower(Encoding.UTF8.GetBytes(s))})",
                byte[] b => $"bytes({Convert.ToHexStringLower(b)})",
                DateTimeOffset dto => $"dto({dto.UtcTicks.ToString(CultureInfo.InvariantCulture)})",
                DateOnly d => $"date({d.DayNumber.ToString(CultureInfo.InvariantCulture)})",
                FactFile f => $"file({f.Folder?.Name ?? "<null>"}|{f.Path}|{f.Size.ToString(CultureInfo.InvariantCulture)}|{f.ModifiedAt.UtcTicks.ToString(CultureInfo.InvariantCulture)}|{f.Hash})",
                bool b => b ? "true" : "false",
                IFormattable formattable => formattable.ToString(format: null, CultureInfo.InvariantCulture),
                _ => value.ToString() ?? string.Empty,
            };
        }

        public void Dispose()
        {
            foreach (var p in _openedPartitions)
            {
                p.DisposeAsync()
                    .AsTask()
                    .GetAwaiter()
                    .GetResult();
            }
            _openedPartitions.Clear();
            _engine?.DisposeAsync()
                .AsTask()
                .GetAwaiter()
                .GetResult();
            if (Directory.Exists(_rootDir))
            {
                Directory.Delete(_rootDir, recursive: true);
            }
        }
    }
}
