namespace FactsLib.Tests;

/// <summary>Works with files at random, and compares the results with <see cref="FileModel" />.</summary>
public sealed class FileModelTests
{
    private const int StepCount = 150;

    private static readonly string[] Names = ["ana.pdf", "ion.pdf", "ema.pdf"];

    // Some have the same length, so that only hashing can tell them apart.
    private static readonly string[] Texts = ["a", "b", "cc", "dd"];

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static string Pick(Random random, string[] items) => items[random.Next(items.Length)];

    [Theory]
    [InlineData(1)]
    [InlineData(2)]
    [InlineData(3)]
    [InlineData(4)]
    public async Task FilesMatchTheModel(int seed)
    {
        var random = new Random(seed);
        await using var database = await FileDatabase.Create();
        var model = new FileModel(database.ScansPath);
        var problemCount = 0;
        var deletedCount = 0;
        for (var step = 0; step < StepCount; step++)
        {
            switch (random.Next(14))
            {
                case < 3:
                    WriteScan(database, model, random);
                    break;
                case < 6:
                    await Record(database, model, random);
                    break;
                case 6:
                    await Retract(database, model, random);
                    break;
                case 7 or 8:
                    await Draw(database, model, random);
                    break;
                case 9:
                    await Enter(database, model, random);
                    break;
                case 10:
                    await Withdraw(database, model, random);
                    break;
                case 11:
                    Damage(model, random);
                    break;
                case 12:
                    deletedCount += await CleanUp(database, model);
                    break;
                default:
                    var hashing = (FileHashing) random.Next(2);
                    problemCount += await Check(database, model, hashing);
                    break;
            }
            await AssertSame(database, model);
        }

        // Otherwise the model would not say much.
        Assert.NotEqual(expected: 0, actual: problemCount);
        Assert.NotEqual(expected: 0, actual: deletedCount);
    }

    private static void WriteScan(FileDatabase database, FileModel model, Random random)
    {
        var name = Pick(random, Names);
        if (random.Next(5) == 0)
        {
            model.ScansOnDisk.Remove(name);
            File.Delete(model.PathOf(name));
            return;
        }
        var text = Pick(random, Texts);
        var day = random.Next(minValue: 1, maxValue: 4);
        var scan = new ModelScan(text, day);
        model.ScansOnDisk[name] = scan;
        database.WriteScan(name: name, text: scan.Text, scan.Day);
    }

    private static async Task Record(FileDatabase database, FileModel model, Random random)
    {
        var name = Pick(random, Names);
        if (!model.ScansOnDisk.ContainsKey(name))
        {
            await Assert.ThrowsAsync<InputFileException>(() => database.RecordScan(name));
            return;
        }
        model.Record(name);
        await database.RecordScan(name);
    }

    private static async Task Retract(FileDatabase database, FileModel model, Random random)
    {
        var name = Pick(random, Names);
        model.Scans.Remove(name);
        using var changes = database.Year.NewChangeSet();
        changes.Retract(Pdf.NewKey(name));
        await changes.Save(Ct);
    }

    /// <summary>Some jobs write a file and then fail. The next run tries them again.</summary>
    private static async Task Draw(FileDatabase database, FileModel model, Random random)
    {
        var pending = model.GetPending();
        var drawn = new HashSet<string>();
        await database.RunDraw(async job =>
        {
            var name = job.Inputs.Pdf.Path.GetValue();
            drawn.Add(name);
            var scan = model.Scans[name].Text;
            var text = $"drawn {scan}";
            var image = await FileDatabase.Write(job.CreateFile("1.png"), text);
            if (random.Next(4) == 0)
            {
                job.Fail("Nobody can read it.");
                model.DrawnFor[name] = null;
                return;
            }
            var page = new Page(FileDatabase.PageOf(name), image);
            job.Complete(page);
            model.DrawnFor[name] = scan;
            model.Drawn[name] = new ModelImage(FullPath: image.FullPath, Text: text);
        });
        Assert.Equal(expected: pending, actual: drawn);
    }

    /// <summary>One or two entries get the same new file, or a copy of a scan.</summary>
    private static async Task Enter(FileDatabase database, FileModel model, Random random)
    {
        using var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        // Nothing uses it, so it is deleted.
        await FileDatabase.Write(files.CreateFile("image.png"), "unused");
        var name = Pick(random, Names);
        FactFile image;
        string text;
        if (model.ScansOnDisk.ContainsKey(name) && random.Next(2) == 0)
        {
            var input = await database.Year.InputFile(database.Scans, name, Ct);
            text = model.ReadInput(name).Text;
            if (text != model.ScansOnDisk[name].Text)
            {
                await Assert.ThrowsAsync<EngineFileException>(() => files.CopyFile(input, "image.png", Ct));
                return;
            }
            image = await files.CopyFile(input, "image.png", Ct);
        }
        else
        {
            text = Pick(random, Texts);
            image = await FileDatabase.Write(files.CreateFile("image.png"), text);
        }
        foreach (var path in Names.Take(random.Next(minValue: 1, maxValue: 3)))
        {
            var key = FileDatabase.PageOf(path);
            changes.AddManualEntry(new Page(key, image));
            model.Entered[key] = new ModelImage(FullPath: image.FullPath, Text: text);
        }
        await changes.Save(Ct);
    }

    private static async Task Withdraw(FileDatabase database, FileModel model, Random random)
    {
        var key = FileDatabase.PageOf(Pick(random, Names));
        model.Entered.Remove(key);
        using var changes = database.Year.NewChangeSet();
        changes.WithdrawManualEntry(Page.NewKey(key));
        await changes.Save(Ct);
    }

    /// <summary>Changes or deletes a written file, as another program could.</summary>
    private static void Damage(FileModel model, Random random)
    {
        var images = model.GetPages()
            .Values
            .Where(image => model.ReadImage(image) is not null)
            .OrderBy(static image => image.FullPath, StringComparer.Ordinal)
            .ToArray();
        if (images.Length == 0)
        {
            return;
        }
        var image = images[random.Next(images.Length)];
        if (random.Next(2) == 0)
        {
            model.Damaged[image.FullPath] = null;
            File.Delete(image.FullPath);
            return;
        }
        var text = random.Next(2) == 0 ? image.Text : "damaged";
        model.Damaged[image.FullPath] = text;
        File.WriteAllText(path: image.FullPath, contents: text);
    }

    private static async Task<int> CleanUp(FileDatabase database, FileModel model)
    {
        var before = database.ListWrittenFiles();
        await database.Engine.DeleteUnusedFiles(Ct);
        var after = database.ListWrittenFiles();
        var kept = model.GetKeptFiles()
            .Select(path => Path.GetRelativePath(relativeTo: database.FilesPath, path: path))
            .Select(static path => path.Replace(oldChar: '\\', newChar: '/'))
            .Order(StringComparer.Ordinal);
        Assert.Equal(expected: kept, actual: after);
        return before.Length - after.Length;
    }

    private static async Task<int> Check(FileDatabase database, FileModel model, FileHashing hashing)
    {
        var expected = model.Check(hashing);
        var problems = await database.FindProblems(hashing);
        var actual = problems
            .Select(static problem => new ModelProblem(problem.FullPath, problem.Problem))
            .ToHashSet();
        Assert.Equal(expected: expected, actual: actual);
        // A file of several facts is reported once.
        Assert.Equal(expected: expected.Count, actual: problems.Count);
        return expected.Count;
    }

    private static async Task AssertSame(FileDatabase database, FileModel model)
    {
        var scans = new Dictionary<string, ModelScan>();
        await using (var pdfs = database.Year.QueryAllCurrent<Pdf>(Ct))
        {
            await foreach (var accessor in pdfs)
            {
                var pdf = accessor.GetValue();
                var text = Texts.Single(text => HashOf(text) == pdf.File.Hash);
                scans.Add(pdf.Path, new ModelScan(text, pdf.File.ModifiedAt.Day));
            }
        }
        Assert.Equal(expected: model.Scans, actual: scans);

        var pages = new Dictionary<PageKey, ModelImage>();
        await using (var current = database.Year.QueryAllCurrent<Page>(Ct))
        {
            await foreach (var accessor in current)
            {
                var page = accessor.GetValue();
                var expected = model.GetPages()[page.Key];
                Assert.Equal(expected: HashOf(expected.Text), actual: page.Image.Hash);
                pages.Add(page.Key, new ModelImage(FullPath: page.Image.FullPath, Text: expected.Text));
                if (model.ReadImage(expected) is { } text)
                {
                    Assert.Equal(expected: text, actual: await FileDatabase.Read(page.Image));
                }
            }
        }
        Assert.Equal(expected: model.GetPages(), actual: pages);
    }

    private static Hash<byte[]> HashOf(string text)
    {
        var bytes = System.Text.Encoding.UTF8.GetBytes(text);
        return Hash.Of(bytes);
    }
}
