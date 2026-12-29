namespace FactsLib.Tests;

public sealed class OptionalPublishErrorTests
{
    [Fact]
    public void TheDefaultHasNoError()
    {
        OptionalPublishError none = default;

        Assert.False(none.HasValue);
        Assert.Equal(expected: OptionalPublishError.Null, actual: none);
        var hasError = none.TryGetValue(out _);
        Assert.False(hasError);
        Assert.Throws<InvalidOperationException>(() => none.ValueOrThrow);
        Assert.Equal(expected: string.Empty, actual: none.ToString());
    }

    [Fact]
    public void AnErrorIsWrapped()
    {
        var error = new PublishError("It is a folder.", OptionalOsErrorCode.Null);

        OptionalPublishError wrapped = error;

        Assert.True(wrapped.HasValue);
        var hasError = wrapped.TryGetValue(out var actual);
        Assert.True(hasError);
        Assert.Equal(expected: error, actual: actual);
        Assert.Equal(expected: error, actual: (PublishError) wrapped);
        Assert.Equal(expected: "It is a folder.", actual: wrapped.ToString());
    }

    [Fact]
    public void AnErrorNeedsAMessage()
    {
        Assert.Throws<ArgumentException>(() => new PublishError(string.Empty, OptionalOsErrorCode.Null));
    }
}
