using FactsLib.Native;

namespace FactsLib;

/// <summary>How an attempt ended.</summary>
public enum AttemptEnding
{
    /// <summary>Its result was saved.</summary>
    Accepted = 1,

    /// <summary>It had a result, but something that it read had changed, so the result was not saved.</summary>
    Rejected = 2,

    /// <summary>It threw an exception or reported a failure, or its result could not be saved.</summary>
    Failed = 3,

    /// <summary>It was given up before it had a result.</summary>
    Cancelled = 4,

    /// <summary>Its process died.</summary>
    Interrupted = 5,
}

/// <summary>A page of attempts.</summary>
internal sealed class AttemptPage(NativePage<AttemptPageHandle> page, SchemaModel schema)
{
    private static readonly PageFunctions<AttemptPageHandle> Functions = new(
        NativeMethods.QueryNextAttempts,
        NativeMethods.AttemptPageCount,
        NativeMethods.AttemptPageFacts);

    internal uint Count => page.Count;

    internal JobFacts Facts { get; } = new(page.Facts, schema);

    internal static AttemptPage? Read(PageRequest request, SchemaModel schema) =>
        request.Read(Functions) is { } page ? new AttemptPage(page, schema) : null;

    internal NativeAttemptRecord ReadAttempt(uint index)
    {
        var code = NativeMethods.GetAttempt(page.Get(), index, out var attempt);
        NativeCall.ThrowIfErrorCode(code);
        return attempt;
    }

    internal InputChange ReadChange(uint attempt, uint index)
    {
        var code = NativeMethods.GetAttemptChange(page.Get(), attempt: attempt, index: index, out var change);
        NativeCall.ThrowIfErrorCode(code);
        return Facts.GetChange(in change);
    }
}

/// <summary>A row of a page of attempts.</summary>
internal readonly struct AttemptRow(AttemptPage page, uint index)
{
    internal AttemptId Id => Read().Id;

    internal RunId Run => Read().Run;

    internal JobReference Job
    {
        get
        {
            var attempt = Read();
            return page.Facts.GetJob(in attempt.Job);
        }
    }

    /// <summary>The key of the anchor fact, or null if the rule has no anchor.</summary>
    internal RowLocation? Anchor
    {
        get
        {
            var attempt = Read();
            return page.Facts.FindAnchor(in attempt.Job);
        }
    }

    internal ImplementationVersion Version => new(checked((int) Read().Version.Number));

    internal DateTimeOffset StartedAt => PropertyCodec.FromUnixTicks(Read().StartedAt.Ticks);

    internal DateTimeOffset? EndedAt => Read().EndedAt.ToOptional();

    internal AttemptEnding? Ending
    {
        get
        {
            var ending = Read().Ending;
            return ending == FactsAttemptEnding.Running ? null : (AttemptEnding) ending;
        }
    }

    internal string? Error => ToText(Read().Error);

    internal string? ErrorDetails => ToText(Read().ErrorDetails);

    internal StaleReasons Reasons => new(Read().Reasons);

    internal IReadOnlyList<InputChange> Changes
    {
        get
        {
            var (attempts, attempt) = (page, index);
            return new LazyList<InputChange>(
                Read().ChangeCount,
                change => attempts.ReadChange(attempt: attempt, index: change));
        }
    }

    internal Inputs<TInputs> GetInputs<TInputs>() where TInputs : notnull
    {
        var attempt = Read();
        var inputs = page.Facts.GetInputs(in attempt.Job);
        return new Inputs<TInputs>(inputs);
    }

    private NativeAttemptRecord Read()
    {
        if (page is null)
        {
            throw new InvalidOperationException("The attempt is not initialized.");
        }
        return page.ReadAttempt(index);
    }

    private string? ToText(NativeText text)
    {
        var copy = text.ToOptionalString();
        GC.KeepAlive(page);
        return copy;
    }
}
