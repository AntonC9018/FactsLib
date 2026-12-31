using System.Linq.Expressions;

namespace FactsLib.Tests;

public sealed class ParsedFilterTests
{
    private static readonly ParsedFilter<Sample, string> InGroup =
        Filter.Parse((Sample sample, string group) => sample.Key.Group == group);

    private static readonly ParsedFilter<Sample, string, int> HasGroupAndNumber = Filter.Parse(
        (Sample sample, string group, int number) => sample.Key.Group == group && number == sample.Key.Number);

    private static readonly ParsedFilter<Sample, SampleKey> HasKey = Filter.Parse(
        (Sample sample, SampleKey key) => sample.Key.Group == key.Group && sample.Key.Number == key.Number);

    private static readonly ParsedFilter<Sample, string> NotInGroup =
        Filter.Parse((Sample sample, string group) => !(sample.Key.Group == group || sample.Id == 3));

    private static readonly ParsedFilter<Sample, string?> HasNote =
        Filter.Parse((Sample sample, string? note) => sample.Note == note);

    private static readonly ParsedFilter<Sample, DocType> HasType =
        Filter.Parse((Sample sample, DocType type) => sample.Type == type);

    private static readonly ParsedFilter<Sample, DocType?> HasMaybeType =
        Filter.Parse((Sample sample, DocType? type) => sample.Type == type || sample.Id == 2);

    private static readonly ParsedFilter<Sample, int> HasBig =
        Filter.Parse((Sample sample, int big) => sample.Big == big);

    private static readonly ParsedFilter<Sample, UnsignedCode, LongCode> HasCodes = Filter.Parse(
        (Sample sample, UnsignedCode unsigned, LongCode @long) => sample.Unsigned == unsigned && sample.Long == @long);

    private static readonly ParsedFilter<Sample, bool, Guid, DateTimeOffset> HasValues = Filter.Parse(
        (Sample sample, bool flag, Guid token, DateTimeOffset at) =>
            sample.Flag == flag && sample.Token == token && sample.At == at);

    private static readonly ParsedFilter<Sample, Hash<string>, Fingerprint<string>> HasHashes = Filter.Parse(
        (Sample sample, Hash<string> digest, Fingerprint<string> print) =>
            sample.Digest == digest && sample.Print == print);

    private static readonly ParsedFilter<Sample, FactFile> HasFile =
        Filter.Parse((Sample sample, FactFile file) => sample.File.Hash == file.Hash);

    private static readonly ParsedFilter<Sample, string> HasTrimmedNote =
        Filter.Parse((Sample sample, string note) => sample.Note == note.Trim());

    private static readonly Filter<Sample, ValueTuple> IsTitle =
        Filter.Parse((Sample sample) => sample.Type == DocType.Title);

    private static readonly Filter<Sample, ValueTuple> HasNoSpare =
        Filter.Parse((Sample sample) => sample.Spare == null);

    private static readonly Filter<Sample, ValueTuple> HasAnyNote =
        Filter.Parse((Sample sample) => sample.Note != null);

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task AParsedFilterFindsTheFactsThatTheLambdaAccepts()
    {
        using var temp = new TempFolder();
        await using var database = await SampleDatabase.Open(temp, Ct);
        var first = SampleDatabase.First;
        var third = SampleDatabase.Third;

        await AssertFinds(InGroup.With("first"), static s => s.Key.Group == "first", count: 2);
        await AssertFinds(InGroup.With("other"), static s => s.Key.Group == "other", count: 0);
        await AssertFinds(HasGroupAndNumber.With("first", 3), static s => s.Id == 3, count: 1);
        await AssertFinds(HasKey.With(third.Key), s => s.Key == third.Key, count: 1);
        await AssertFinds(NotInGroup.With("first"), static s => s.Id == 2, count: 1);
        await AssertFinds(HasNote.With("third"), static s => s.Note == "third", count: 1);
        await AssertFinds(HasNote.With(value: null), static s => s.Note is null, count: 1);
        await AssertFinds(HasType.With(DocType.Other), static s => s.Type == DocType.Other, count: 2);
        await AssertFinds(HasMaybeType.With(DocType.Title), static s => s.Id is 1 or 2, count: 2);
        await AssertFinds(HasBig.With(5), static s => s.Big == 5, count: 1);
        await AssertFinds(
            HasCodes.With(UnsignedCode.Greatest, LongCode.Greatest),
            static s => s.Long == LongCode.Greatest,
            count: 1);
        await AssertFinds(HasValues.With(first: true, first.Token, first.At), static s => s.Flag, count: 1);
        await AssertFinds(HasHashes.With(first.Digest, first.Print), s => s.Digest == first.Digest, count: 2);
        await AssertFinds(HasFile.With(first.File), s => s.File.Hash == first.File.Hash, count: 2);
        await AssertFinds(HasTrimmedNote.With(" third "), static s => s.Note == "third", count: 1);
        await AssertFinds(IsTitle, static s => s.Type == DocType.Title, count: 1);
        await AssertFinds(HasNoSpare, static s => s.Spare is null, count: 2);
        await AssertFinds(HasAnyNote, static s => s.Note is not null, count: 2);

        Task AssertFinds<TValues>(Filter<Sample, TValues> filter, Func<Sample, bool> accepts, int count) =>
            database.AssertFinds(filter, accepts, count, Ct);
    }

    [Fact]
    public async Task EachQueryReadsTheVariablesFromOutsideAgain()
    {
        using var temp = new TempFolder();
        await using var database = await SampleDatabase.Open(temp, Ct);
        var id = 1;
        var filter = Filter.Parse((Sample sample) => sample.Id == id);

        await database.AssertFinds(filter, static s => s.Id == 1, count: 1, Ct);
        id = 2;
        await database.AssertFinds(filter, static s => s.Id == 2, count: 1, Ct);
    }

    [Fact]
    public async Task APropertyThatAlwaysHasAValueIsNotComparedWithNull()
    {
        using var temp = new TempFolder();
        await using var database = await SampleDatabase.Open(temp, Ct);

        var filter = InGroup.With(null!);

        await using var found = database.Partition.QueryCurrent(filter, Ct);
        await Assert.ThrowsAnyAsync<Exception>(async () =>
        {
            await foreach (var _ in found)
            {
            }
        });
    }

    public static TheoryData<Expression<Func<Sample, int, bool>>, string> Refused { get; } = new()
    {
        { (sample, number) => sample.Id > number, "only `==` and `!=` are supported" },
        { (sample, number) => sample.Flag, "only `==` and `!=` are supported" },
        { (sample, number) => number == 1, "it does not use the fact" },
        { (sample, number) => sample.Id == sample.Version, "both sides use the fact" },
        { (sample, number) => sample.Id + 1 == number, "it is not a property of the fact" },
        { (sample, number) => sample.Key == new SampleKey("a", number), "Compare each of its properties" },
        { (sample, number) => sample.Photo == new byte[number], "files are compared by their hash" },
    };

    [Theory]
    [MemberData(nameof(Refused), DisableDiscoveryEnumeration = true)]
    public void WhatTheEngineCannotCheckIsRefused(Expression<Func<Sample, int, bool>> filter, string reason)
    {
        var error = Assert.Throws<ArgumentException>(paramName: "filter", () => Filter.Parse(filter));
        Assert.Contains(expectedSubstring: reason, actualString: error.Message, StringComparison.Ordinal);
    }
}
