using FactsLib.Native;

namespace FactsLib;

/// <summary>How a run ended.</summary>
public enum RunEnding
{
    /// <summary>The host finished it.</summary>
    Finished = 1,

    /// <summary>It was given up.</summary>
    Cancelled = 2,

    /// <summary>Its process died.</summary>
    Interrupted = 3,
}

/// <summary>One pass over the work of a partition. This is a copy, which stays readable.</summary>
public readonly struct RunRecord
{
    internal RunRecord(in NativeRunRecord run)
    {
        Id = run.Id;
        StartedAt = PropertyCodec.FromUnixTicks(run.StartedAt.Ticks);
        EndedAt = run.EndedAt.ToOptional();
        Ending = run.Ending == FactsRunEnding.Open ? null : (RunEnding) run.Ending;
    }

    /// <summary>The id of the run in the database.</summary>
    public RunId Id { get; }

    /// <summary>When it was started.</summary>
    public DateTimeOffset StartedAt { get; }

    /// <summary>When it ended. Null while it is open, or if nobody knows when it was interrupted.</summary>
    public DateTimeOffset? EndedAt { get; }

    /// <summary>How it ended, or null while it is open.</summary>
    public RunEnding? Ending { get; }

    /// <inheritdoc />
    public override string ToString() => $"{Id}: {Ending?.ToString() ?? "Open"}";

    /// <summary>Returns null after the last page.</summary>
    internal static ResultPage<RunRecord>? ReadPage(PageRequest request)
    {
        using var page = request.Read<RunPageHandle>(NativeMethods.QueryNextRuns);
        if (page is null)
        {
            return null;
        }
        var countCode = NativeMethods.RunPageCount(page, out var count);
        NativeCall.ThrowIfErrorCode(countCode);
        var runs = new RunRecord[count];
        for (uint index = 0; index < count; index++)
        {
            var code = NativeMethods.GetRun(page, index, out var run);
            NativeCall.ThrowIfErrorCode(code);
            runs[index] = new RunRecord(in run);
        }
        return new ResultPage<RunRecord>(count, index => runs[index]);
    }
}
