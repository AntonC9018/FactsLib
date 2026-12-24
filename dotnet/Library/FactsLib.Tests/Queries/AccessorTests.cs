using System.Text;

namespace FactsLib.Tests;

public sealed class AccessorTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task AccessorMemory_FormattingDictionaryAndLifetime()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string dbPath = temp.PathOf("memory.db");

        var facts = new FactsBuilder();
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<BulkItem>();

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);

        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using Partition part = await engine.OpenPartition(years, new Year(2026), openOpts, ct);

        // Insert 301 rows so QueryAllCurrent spans more than one 256-row page,
        // including two distinct rows with equal text ("item-0").
        const int uniqueRows = 300;
        const int rowCount = uniqueRows + 1;
        var items = new List<BulkItem>(rowCount);
        for (int i = 0; i < uniqueRows; i++)
        {
            items.Add(new BulkItem(Id: i, Text: $"item-{i}", Payload: [(byte) (i & 0xFF), 1, 2]));
        }
        items.Add(new BulkItem(Id: uniqueRows, Text: "item-0", Payload: [9, 9, 9]));

        using (ChangeSet cs = part.NewChangeSet())
        {
            cs.RecordRange(items);
            await cs.Save(ct);
        }

        Accessor<BulkItem> savedFromFirstPage = default;
        Accessor<string> savedTextFromFirstPage = default;
        Accessor<byte[]> savedPayloadFromFirstPage = default;
        Accessor<string> firstItemZeroText = default;
        Accessor<string> secondItemZeroText = default;
        var dict = new Dictionary<Accessor<string>, int>();
        var copiedTexts = new List<string>(rowCount);
        bool checkedFormatting = false;
        bool firstPageReadableOnSecondPage = false;

        int seen = 0;
        await using var found = part.QueryAllCurrent<BulkItem>(ct);
        await foreach (Accessor<BulkItem> row in found)
        {
            if (seen == 0)
            {
                savedFromFirstPage = row;
                savedTextFromFirstPage = row.Text;
                savedPayloadFromFirstPage = row.Payload;
                dict[row.Text] = row.Id;

                byte[] expectedUtf8 = Encoding.UTF8.GetBytes($"item-{row.Id}");
                var rawUtf8 = row.Text.GetRawUtf8();
                Assert.Equal(expectedUtf8, rawUtf8.ToArray());
                var rawBytes = row.Payload.GetRawBytes();
                Assert.Equal([(byte) (row.Id & 0xFF), 1, 2], rawBytes.ToArray());

                if (!checkedFormatting)
                {
                    checkedFormatting = true;
                    AssertTextFormatting(row.Text, $"item-{row.Id}");
                }
            }
            else if (seen == 256)
            {
                // Kept query accessors remain readable across page boundaries even after forced GC.
                ForceGc();
                int keptId = savedFromFirstPage.Id;
                byte[] expectedKeptUtf8 = Encoding.UTF8.GetBytes($"item-{keptId}");
                byte[] expectedKeptPayload = [(byte) (keptId & 0xFF), 1, 2];
                var rawUtf8 = savedTextFromFirstPage.GetRawUtf8();
                Assert.Equal(expectedKeptUtf8, rawUtf8.ToArray());
                Assert.Equal($"item-{keptId}", savedTextFromFirstPage.GetValue());
                var rawBytes = savedPayloadFromFirstPage.GetRawBytes();
                Assert.Equal(expectedKeptPayload, rawBytes.ToArray());
                Assert.Equal(expectedKeptPayload, savedPayloadFromFirstPage.GetValue());
                firstPageReadableOnSecondPage = true;
            }

            if (row.Id == 0)
            {
                firstItemZeroText = row.Text;
            }
            else if (row.Id == uniqueRows)
            {
                secondItemZeroText = row.Text;
            }

            copiedTexts.Add(row.Text.GetValue());
            seen++;
        }

        Assert.Equal(rowCount, seen);
        Assert.True(firstPageReadableOnSecondPage);
        Assert.Equal(rowCount, copiedTexts.Count);
        Assert.Contains("item-0", copiedTexts);
        Assert.Contains("item-299", copiedTexts);
        Assert.Single(dict);

        // Two distinct rows with equal text agree on Equals and GetHashCode.
        Assert.Equal(firstItemZeroText, secondItemZeroText);
        Assert.Equal(firstItemZeroText.GetHashCode(), secondItemZeroText.GetHashCode());
        var textDict = new Dictionary<Accessor<string>, int>
        {
            [firstItemZeroText] = 1,
        };
        Assert.True(textDict.ContainsKey(secondItemZeroText));
        textDict[secondItemZeroText] = 2;
        Assert.Single(textDict);
        Assert.Equal(2, textDict[firstItemZeroText]);

        // Kept accessors remain readable after the query loop finishes and GC runs.
        ForceGc();
        int savedIdAfterLoop = savedFromFirstPage.Id;
        string savedTextAfterLoop = savedTextFromFirstPage.GetValue();
        byte[] savedPayloadAfterLoop = [(byte) (savedIdAfterLoop & 0xFF), 1, 2];
        Assert.Equal($"item-{savedIdAfterLoop}", savedTextAfterLoop);
        var rawUtf8AfterLoop = savedTextFromFirstPage.GetRawUtf8();
        Assert.Equal(Encoding.UTF8.GetBytes(savedTextAfterLoop), rawUtf8AfterLoop.ToArray());
        var rawBytesAfterLoop = savedPayloadFromFirstPage.GetRawBytes();
        Assert.Equal(savedPayloadAfterLoop, rawBytesAfterLoop.ToArray());
        Assert.Equal(savedPayloadAfterLoop, savedPayloadFromFirstPage.GetValue());

        // They also remain readable after closing the partition, but not after closing the engine.
        await part.DisposeAsync();
        Assert.Equal(savedTextAfterLoop, savedTextFromFirstPage.GetValue());
        await engine.DisposeAsync();
        Assert.Throws<ObjectDisposedException>(() => savedFromFirstPage.GetValue());
        Assert.Throws<ObjectDisposedException>(() => savedTextFromFirstPage.GetValue());
        Assert.Throws<ObjectDisposedException>(() => savedPayloadFromFirstPage.GetRawBytes().Length);
    }

    [Fact]
    public async Task AccessorEqualsAndHashCode_IncludeExtraProperties()
    {
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<Year>();
        var builder = facts.Kind<ComputedCollisionFact>();
        var scanner = builder.AddOptionalProperty<string>("Scanner");
        FactKind<ComputedCollisionFact> kind = builder;

        var dbPath = temp.PathOf("extra-eq.db");
        var dbConn = $"Data Source={dbPath}";
        await using var engine = await facts.Open(dbConn, Ct);
        await engine.Migrate(Ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using var p1 = await engine.OpenPartition(years, new Year(2025), openOpts, Ct);
        await using var p2 = await engine.OpenPartition(years, new Year(2026), openOpts, Ct);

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
        await using var matchingFacts = p1.QueryAllCurrent<ComputedCollisionFact>(Ct);
        await foreach (var x in matchingFacts)
        {
            a1 = x;
        }
        Accessor<ComputedCollisionFact> a2 = default;
        await using var found = p2.QueryAllCurrent<ComputedCollisionFact>(Ct);
        await foreach (var x in found)
        {
            a2 = x;
        }

        Assert.NotEqual(expected: a1, actual: a2);
        var set = new HashSet<Accessor<ComputedCollisionFact>>
        {
            a1,
            a2,
        };
        Assert.Equal(expected: 2, actual: set.Count);
    }

    private static void ForceGc()
    {
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();
    }

    private static void AssertTextFormatting(Accessor<string> accessor, string expected)
    {
        string asString = accessor.ToString();
        Assert.Equal(expected: expected, actual: asString);

        Span<char> charBuf = stackalloc char[32];
        bool charOk = ((ISpanFormattable) accessor).TryFormat(charBuf, out int charsWritten, default, provider: null);
        Assert.True(charOk);
        string formattedChars = new(charBuf[..charsWritten]);
        Assert.Equal(expected: expected, actual: formattedChars);

        Span<byte> utf8Buf = stackalloc byte[32];
        bool utf8Ok = ((IUtf8SpanFormattable) accessor).TryFormat(utf8Buf, out int bytesWritten, default, provider: null);
        Assert.True(utf8Ok);
        string formattedUtf8 = Encoding.UTF8.GetString(utf8Buf[..bytesWritten]);
        Assert.Equal(expected: expected, actual: formattedUtf8);
    }
}
