using System.Diagnostics;
using System.Linq.Expressions;

namespace FactsLib.Tests;

[FactKind]
public sealed record PageOwner([FactKey] PageKey Page, string Student);

public sealed record AttributeInputs(
    Scan Pdf,
    FactCollection<ScanPage> Pages,
    FactCollection<Classification> Classifications);

[FactKind]
public sealed record Word([FactKey] int Id, string? Text, string? Note = null);

[FactKind]
public sealed record Translation([FactKey] int Id, string? Word, string? Note = null);

[FactKind]
public sealed record WordCount([FactKey] int Id);

public sealed record WordInputs(
    Scan Anchor,
    Word? First,
    FactCollection<Word> Words,
    FactCollection<Translation> Translations);

/// <summary>Chapter 7 of the guide.</summary>
public sealed class SetLookupTests
{
    private const string Ion = "ion.pdf";

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static Rule<AttributeInputs, PageOwner[]> DeclareAttribute(FactsBuilder facts)
    {
        facts.Kind<Scan>();
        facts.Kind<ScanPage>();
        facts.Kind<Classification>();
        facts.Kind<PageOwner>();
        var attribute = facts.Rule<AttributeInputs>()
            .ProducingMany<PageOwner>()
            .Create("attribute", version: 1);
        attribute.Anchor(inputs => inputs.Pdf)
            .InvalidatedWhenAnyOfTheseChange(pdf => pdf.Path);
        attribute.LookupSet(inputs => inputs.Pages)
            .Where((inputs, page) => page.Key.Pdf == inputs.Pdf.Path)
            .InvalidatedWhenAnyOfTheseChange(page => page.Key)
            .BlockedIfEmpty();
        attribute.LookupSet(inputs => inputs.Classifications)
            .Match(
                inputs => inputs.Pages,
                (page, classification) => classification.Page == page.Key,
                match => match.BlockedIfUnmatched())
            .InvalidatedWhenAnyOfTheseChange(classification => new { classification.Type, classification.Name });
        return attribute;
    }

    private static Task Attribute(Chunk<AttributeInputs, PageOwner[]> chunk, CancellationToken ct)
    {
        foreach (var job in chunk.Jobs)
        {
            var byPage = new Dictionary<Accessor<PageKey>, Accessor<Classification>>();
            foreach (var classification in job.Inputs.Classifications)
            {
                byPage[classification.Page] = classification;
            }

            string? student = null;
            var owners = new List<PageOwner>();
            foreach (var page in job.Inputs.Pages.SortedBy(page => page.Key.Number))
            {
                var classification = byPage[page.Key];
                if (classification.Name is { } name)
                {
                    student = name.GetValue();
                }
                if (student != null && classification.Type != DocType.Other)
                {
                    var owner = new PageOwner(page.Key.GetValue(), student);
                    owners.Add(owner);
                }
            }
            job.Complete(owners.ToArray());
        }
        return Task.CompletedTask;
    }

    [Fact]
    public async Task EachPageBelongsToTheLastStudentNamedBeforeIt()
    {
        await using var database = await RuleDatabase<Rule<AttributeInputs, PageOwner[]>>.Create(
            DeclareAttribute,
            shuffleSeed: 7);
        var scan = new Scan(Ion, PageCount: 12);
        var other = new Scan("other.pdf", PageCount: 1);
        await database.Record(scan, other);
        await AssertRuns(expectedAttempts: 0);

        // Two pages have no classification yet, and page 10 comes after page 2.
        int[] numbers = [10, 2, 1];
        await database.Record(numbers.Select(static number => NewPage(number)).ToArray());
        await Classify(number: 1, name: "Ion");
        await AssertRuns(expectedAttempts: 0);
        await Classify(number: 2, name: null);
        await Classify(number: 10, name: "Ana");
        await AssertRuns(expectedAttempts: 1, "1 Ion", "2 Ion", "10 Ana");

        // The rule does not depend on the text of a page.
        await database.Record(NewPage(number: 2, text: "corrected"));
        await AssertRuns(expectedAttempts: 1, "1 Ion", "2 Ion", "10 Ana");
        await Classify(number: 2, name: "Maria");
        await AssertRuns(expectedAttempts: 2, "1 Ion", "2 Maria", "10 Ana");

        // A page joins and waits for its classification. What the job made before stays.
        await database.Record(NewPage(number: 11));
        await AssertRuns(expectedAttempts: 2, "1 Ion", "2 Maria", "10 Ana");
        await Classify(number: 11, name: null, DocType.Other);
        await AssertRuns(expectedAttempts: 3, "1 Ion", "2 Maria", "10 Ana");

        static ScanPage NewPage(int number, string text = "text") => new(new PageKey(Ion, number), text);

        Task Classify(int number, string? name, DocType type = DocType.Title)
        {
            var page = new PageKey(Ion, number);
            return database.Record(new Classification(page, type, name, Count: null));
        }

        async Task AssertRuns(int expectedAttempts, params string[] owners)
        {
            await database.RunOnce(database.Declarations.RunWith(Attribute, chunkSize: 10));
            Assert.Equal(expected: expectedAttempts, actual: database.ReadAttempts().Count);
            var saved = await database.ReadCurrent<PageOwner>();
            var actual = saved
                .OrderBy(static owner => owner.Page.Number)
                .Select(static owner => $"{owner.Page.Number} {owner.Student}");
            Assert.Equal(expected: owners, actual: actual);
        }
    }

    private static readonly Word[] Words =
    [
        new(1, "a"),
        new(2, "a", Note: "noun"),
        new(3, Text: null),
        new(4, "b"),
    ];

    private static readonly Translation[] Translations =
    [
        new(1, "a"),
        new(2, "a", Note: "noun"),
        new(3, Word: null),
        new(4, "c"),
    ];

    [Fact]
    public async Task AMatchFindsTheFactsThatBelongToAFactOfTheSet()
    {
        // Two words have the same text, but each fact is in the set once.
        await AssertMatches((word, translation) => translation.Word == word.Text, 1, 2, 3);
        await AssertMatches((word, translation) => word.Id == translation.Id, 1, 2, 3, 4);
        await AssertMatches((word, translation) => translation.Word != word.Text, 1, 2, 3, 4);
        // Both comparisons must hold for the same word.
        await AssertMatches(
            (word, translation) => translation.Word == word.Text && translation.Id != word.Id,
            1,
            2);
        await AssertMatches((word, translation) => translation.Word == word.Text && translation.Note == null, 1, 3);
        await AssertMatches((word, translation) => translation.Word == word.Text && word.Note != null, 1, 2);
        await AssertMatches((word, translation) => translation.Word == word.Text && word.Text == null, 3);
        // One word has no text, and equals the notes that are missing.
        await AssertMatches((word, translation) => translation.Note == word.Text, 1, 3, 4);
        await AssertMatches((word, translation) => translation.Note == word.Text && translation.Note != null);
    }

    private static Task AssertMatches(Expression<Func<Word, Translation, bool>> condition, params int[] expected)
    {
        return AssertFound(
            rule =>
            {
                rule.LookupSet(inputs => inputs.Words);
                rule.LookupSet(inputs => inputs.Translations)
                    .Match(inputs => inputs.Words, condition);
            },
            expected);
    }

    [Fact]
    public async Task AFactMustMeetEveryConditionAndMatch()
    {
        await AssertFound(
            rule =>
            {
                rule.LookupSet(inputs => inputs.Words)
                    .Where((_, word) => word.Id != 1);
                rule.LookupSet(inputs => inputs.Translations)
                    .Where((_, translation) => translation.Id != 4)
                    .Match(inputs => inputs.Words, (word, translation) => translation.Id == word.Id)
                    .Match(inputs => inputs.Words, (word, translation) => translation.Word == word.Text);
            },
            expected: [2, 3]);
    }

    [Fact]
    public async Task ASetCanUseAnInputThatMayBeMissing()
    {
        await AssertFoundAmong(Words, expected: [1, 2]);
        await AssertFoundAmong(Words[1..], expected: []);

        static async Task AssertFoundAmong(IReadOnlyCollection<Word> words, int[] expected)
        {
            var found = await Find(
                static rule =>
                {
                    rule.LookupSet(inputs => inputs.Words);
                    rule.LookupSet(inputs => inputs.Translations)
                        .Where((inputs, translation) => translation.Word == inputs.First!.Text);
                },
                words);
            Assert.Equal(expected: expected, actual: found);
        }
    }

    [Fact]
    public async Task AJobWaitsWhileAConditionBlocksIt()
    {
        // The word "b" has no translation.
        await AssertBlocks(static match => match.BlockedIfUnmatched(), hasNull: false, expected: null, "a", "b");
        await AssertBlocks(static match => match.BlockedIfUnmatched(), hasNull: false, expected: [1, 2], "a");
        // A word without a text has nothing to match by, so it only counts if the rule says so.
        await AssertBlocks(static match => match.BlockedIfUnmatched(), hasNull: true, expected: [1, 2], "a");
        await AssertBlocks(static match => match.BlockedIfNullOrUnmatched(), hasNull: true, expected: null, "a");
        await AssertBlocks(static match => match.BlockedIfNullOrUnmatched(), hasNull: false, expected: [1, 2], "a");
        await AssertBlocks(
            static match =>
            {
                match.BlockedIfNullOrUnmatched();
                match.BlockedIfUnmatched();
            },
            hasNull: true,
            expected: null,
            "a");
        // An empty set has no fact without a match.
        await AssertBlocks(static match => match.BlockedIfNullOrUnmatched(), hasNull: false, expected: []);

        static async Task AssertBlocks(
            Action<MatchBuilder> match,
            bool hasNull,
            int[]? expected,
            params string[] texts)
        {
            var words = texts
                .Select(static (text, index) => new Word(index, text))
                .ToList();
            if (hasNull)
            {
                words.Add(new Word(words.Count, Text: null));
            }
            var found = await Find(
                rule =>
                {
                    rule.LookupSet(inputs => inputs.Words);
                    rule.LookupSet(inputs => inputs.Translations)
                        .Where((_, translation) => translation.Word != null)
                        .Match(
                            inputs => inputs.Words,
                            (word, translation) => translation.Word == word.Text,
                            match);
                },
                words);
            Assert.Equal(expected: expected, actual: found);
        }
    }

    [Fact]
    public async Task AJobWaitsWhileItsSetIsEmpty()
    {
        await AssertFound(static rule => Declare(rule, id: 1), expected: [1, 2, 3, 4]);
        await AssertFound(static rule => Declare(rule, id: 9), expected: null);
        await AssertFound(static rule => DeclareBoth(rule, id: 1, translation: 2), expected: [2]);
        await AssertFound(static rule => DeclareBoth(rule, id: 1, translation: 9), expected: null);
        await AssertFound(static rule => DeclareBoth(rule, id: 9, translation: 9), expected: null);

        static void Declare(RuleBuilder<WordInputs, WordCount> rule, int id)
        {
            rule.LookupSet(inputs => inputs.Words)
                .Where((_, word) => word.Id == id)
                .BlockedIfEmpty();
            rule.LookupSet(inputs => inputs.Translations);
        }

        static void DeclareBoth(RuleBuilder<WordInputs, WordCount> rule, int id, int translation)
        {
            rule.LookupSet(inputs => inputs.Words)
                .Where((_, word) => word.Id == id)
                .BlockedIfEmpty();
            rule.LookupSet(inputs => inputs.Translations)
                .Where((_, found) => found.Id == translation)
                .BlockedIfEmpty();
        }
    }

    /// <param name="declare">Declares the sets.</param>
    /// <param name="expected">The ids of the translations that the job finds, or null if it is blocked.</param>
    private static async Task AssertFound(Action<RuleBuilder<WordInputs, WordCount>> declare, int[]? expected)
    {
        var found = await Find(declare, Words);
        Assert.Equal(expected: expected, actual: found);
    }

    private static async Task<int[]?> Find(
        Action<RuleBuilder<WordInputs, WordCount>> declare,
        IReadOnlyCollection<Word> words)
    {
        await using var database = await CreateWords(declare, words);
        await using var run = await database.Partition.StartRun(Ct);
        await using var frontier = await run.Frontier(database.Declarations, Ct);
        await using var chunk = await frontier.Claim(maxJobs: 2, Ct);
        if (chunk is null)
        {
            return null;
        }
        var job = Assert.Single(chunk.Jobs);
        var ids = job.Inputs.Translations.Select(static translation => (int) translation.Id);
        return ids.Order().ToArray();
    }

    private static async Task<RuleDatabase<Rule<WordInputs, WordCount>>> CreateWords(
        Action<RuleBuilder<WordInputs, WordCount>> declare,
        IReadOnlyCollection<Word> words,
        ulong shuffleSeed = 0)
    {
        var database = await RuleDatabase<Rule<WordInputs, WordCount>>.Create(
            facts => DeclareWords(facts, declare),
            shuffleSeed: shuffleSeed);
        await database.Record(new Scan("words", PageCount: 0));
        await database.Record(words.ToArray());
        await database.Record(Translations);
        return database;
    }

    private static Rule<WordInputs, WordCount> DeclareWords(
        FactsBuilder facts,
        Action<RuleBuilder<WordInputs, WordCount>> declare)
    {
        facts.Kind<Scan>();
        facts.Kind<Word>();
        facts.Kind<Translation>();
        facts.Kind<WordCount>();
        var rule = facts.Rule<WordInputs>()
            .Producing<WordCount>()
            .Create("translate", version: 1);
        rule.Anchor(inputs => inputs.Anchor);
        rule.Lookup(inputs => inputs.First)
            .Where((_, word) => word.Id == 1);
        declare(rule);
        return rule;
    }

    [Fact]
    public void AnErrorNamesTheParameterOfTheCaller()
    {
        var facts = new FactsBuilder();
        DeclareWords(facts, Declare);

        static void Declare(RuleBuilder<WordInputs, WordCount> rule)
        {
            var words = rule.LookupSet(inputs => inputs.Words);
            AssertNamed(
                "set",
                () => words.Match(_ => default(FactCollection<Word>), (word, found) => found.Id == word.Id));
            AssertNamed("input", () => rule.Lookup(_ => new Word(1, null)));
        }

        static void AssertNamed(string parameter, Action declare)
        {
            var error = Assert.Throws<ArgumentException>(declare);
            Assert.Equal(expected: parameter, actual: error.ParamName);
        }
    }

    [Fact]
    public async Task ASetIsReadInPlace()
    {
        InputSetId<WordInputs, Word> id = default;
        await using var database = await CreateWords(
            rule =>
            {
                id = rule.LookupSet(inputs => inputs.Words);
                rule.LookupSet(inputs => inputs.Translations)
                    .Where((_, translation) => translation.Id == 9);
            },
            Words);
        FactCollection<Word> words;
        FactCollection<Translation> translations;
        await using (var run = await database.Partition.StartRun(Ct))
        {
            await using var frontier = await run.Frontier(database.Declarations, Ct);
            await using var chunk = await frontier.Claim(maxJobs: 1, Ct);
            Assert.NotNull(chunk);
            var job = Assert.Single(chunk.Jobs);
            words = job.GetInputSet(id);
            Assert.Equal(expected: "Words", actual: id.Name);
            Assert.Equal(expected: 4, actual: words.Count);
            translations = job.Inputs.Translations;
            Assert.Empty(translations);
            // No value is read, but the order is refused all the same.
            AssertNoOrder(translations, static translation => translation.Word);
            AssertNoOrder<Word, byte[]>(words, static _ => throw new UnreachableException());
            Assert.Throws<ArgumentException>(() => job.GetInputSet(default(InputSetId<WordInputs, Word>)));

            Assert.Equal(expected: SumIds(words), actual: words.Sum(static word => (int) word.Id));
            Assert.Throws<ArgumentOutOfRangeException>(() => words[4]);
            Assert.Throws<ArgumentOutOfRangeException>(() => words[-1]);
            var sum = 0;
            var before = GC.GetAllocatedBytesForCurrentThread();
            sum += SumIds(words);
            Assert.Equal(expected: 0, actual: GC.GetAllocatedBytesForCurrentThread() - before);
            Assert.Equal(expected: 10, actual: sum);

            // Null comes first. The words with the same text keep their order.
            var byId = words.SortedBy(static word => -word.Id);
            Assert.Equal(expected: [4, 3, 2, 1], actual: byId.Select(static word => (int) word.Id));
            var byText = byId.SortedBy(static word => word.Text?.GetValue());
            Assert.Equal(expected: [3, 2, 1, 4], actual: byText.Select(static word => (int) word.Id));
        }
        Assert.Throws<ObjectDisposedException>(() => words[0].Id);
        AssertEnded(words);
        AssertEnded(translations);
        Assert.Empty(default(FactCollection<Word>));
    }

    private static void AssertNoOrder<TFact, TValue>(
        FactCollection<TFact> facts,
        Func<Accessor<TFact>, TValue> value)
        where TFact : notnull
    {
        Assert.Throws<ArgumentException>(() => facts.SortedBy(value));
    }

    private static void AssertEnded<TFact>(FactCollection<TFact> facts) where TFact : notnull
    {
        Func<Accessor<TFact>, int> one = static _ => 1;
        Assert.Throws<ObjectDisposedException>(() => facts.Count);
        Assert.Throws<ObjectDisposedException>(() => facts.SortedBy(one));
        Assert.Throws<ObjectDisposedException>(() =>
        {
            foreach (var fact in facts)
            {
                Assert.Fail($"{fact}");
            }
        });
    }

    private static int SumIds(FactCollection<Word> words)
    {
        var sum = 0;
        foreach (var word in words)
        {
            sum += word.Id;
        }
        return sum;
    }

    [Fact]
    public async Task ASeedShufflesASetTheSameWayEachTime()
    {
        var words = Enumerable.Range(start: 1, count: 50)
            .Select(static id => new Word(id, "same"))
            .ToList();
        var first = await ReadOrder(seed: 1);
        Assert.Equal(expected: first, actual: await ReadOrder(seed: 1));
        Assert.NotEqual(expected: first, actual: await ReadOrder(seed: 2));
        var sorted = first.Order();
        Assert.Equal(expected: Enumerable.Range(start: 1, count: 50), actual: sorted);
        Assert.NotEqual(expected: sorted, actual: first);

        async Task<int[]> ReadOrder(ulong seed)
        {
            await using var database = await CreateWords(
                static rule =>
                {
                    rule.LookupSet(inputs => inputs.Words);
                    rule.LookupSet(inputs => inputs.Translations);
                },
                words,
                seed);
            await using var run = await database.Partition.StartRun(Ct);
            await using var frontier = await run.Frontier(database.Declarations, Ct);
            await using var chunk = await frontier.Claim(maxJobs: 1, Ct);
            Assert.NotNull(chunk);
            var job = Assert.Single(chunk.Jobs);
            return job.Inputs.Words
                .Select(static word => (int) word.Id)
                .ToArray();
        }
    }

    [Fact]
    public void ConditionsThatASetCannotUseAreRefused()
    {
        AssertWhereRefused(
            static (inputs, translation) => translation.Id == inputs.Words.Count,
            "uses the set 'Words'. Use Match");
        AssertMatchRefused(static (_, translation) => translation.Id == 1, "Use Where");
        AssertMatchRefused(static (_, translation) => translation.Word == null, "does not compare");
        AssertMatchRefused(static (word, _) => word.Text == null, "does not compare");
        AssertMatchRefused(
            static (word, translation) => translation.Id == word.Id || translation.Word == word.Text,
            "is not a comparison with `==` or `!=`");
        AssertMatchRefused(
            static (word, translation) => translation.Id == word.Id && word.Id == 1,
            "does not use the fact to find");
        AssertMatchRefused(
            static (word, translation) => translation.Id == word.Id + 1,
            "is not a property");
        AssertRefused(
            static rule => rule.LookupSet(inputs => inputs.Words)
                .Match(inputs => inputs.Words, (left, right) => left.Id == right.Id),
            "must be declared with LookupSet before 'Words'");
        AssertRefused(
            static rule =>
            {
                rule.LookupSet(inputs => inputs.Words);
                rule.LookupSet(inputs => inputs.Words);
            },
            "already declared");

        // The build refuses these conditions too, so the tests hide that they are conditions.
        static void AssertWhereRefused(Expression<Func<WordInputs, Translation, bool>> condition, string reason)
        {
            AssertRefused(
                rule =>
                {
                    rule.LookupSet(inputs => inputs.Words);
                    rule.LookupSet(inputs => inputs.Translations)
                        .Where(condition);
                },
                reason);
        }

        static void AssertMatchRefused(Expression<Func<Word, Translation, bool>> condition, string reason)
        {
            AssertRefused(
                rule =>
                {
                    rule.LookupSet(inputs => inputs.Words);
                    rule.LookupSet(inputs => inputs.Translations)
                        .Match(inputs => inputs.Words, condition);
                },
                reason);
        }

        static void AssertRefused(Action<RuleBuilder<WordInputs, WordCount>> declare, string reason)
        {
            var facts = new FactsBuilder();
            var error = Assert.ThrowsAny<Exception>(() => DeclareWords(facts, declare));
            Assert.Contains(expectedSubstring: reason, actualString: error.Message, StringComparison.Ordinal);
        }
    }

    [Fact]
    public async Task ASetThatBlocksCannotSearchWithAnOptionalInput()
    {
        var error = await Assert.ThrowsAsync<ArgumentException>(Create);
        const string problem = "'Translations' of rule 'translate' blocks jobs, but finds nothing without 'First'";
        Assert.Contains(expectedSubstring: problem, actualString: error.Message, StringComparison.Ordinal);

        static Task Create()
        {
            return CreateWords(
                static rule =>
                {
                    rule.LookupSet(inputs => inputs.Words);
                    rule.LookupSet(inputs => inputs.Translations)
                        .Where((inputs, translation) => translation.Word == inputs.First!.Text)
                        .BlockedIfEmpty();
                },
                Words);
        }
    }
}
