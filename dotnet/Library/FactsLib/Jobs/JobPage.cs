using FactsLib.Native;

namespace FactsLib;

/// <summary>A page of jobs.</summary>
internal sealed class JobPage(NativePage<JobPageHandle> page, SchemaModel schema)
{
    private static readonly PageFunctions<JobPageHandle> Functions = new(
        NativeMethods.QueryNextJobs,
        NativeMethods.JobPageCount,
        NativeMethods.JobPageFacts);

    internal uint Count => page.Count;

    internal JobFacts Facts { get; } = new(page.Facts, schema);

    internal static JobPage? Read(PageRequest request, SchemaModel schema) =>
        request.Read(Functions) is { } page ? new JobPage(page, schema) : null;

    internal NativeJob ReadJob(uint index)
    {
        var code = NativeMethods.GetJob(page.Get(), index, out var job);
        NativeCall.ThrowIfErrorCode(code);
        return job;
    }

    internal InputChange ReadChange(uint job, uint index)
    {
        var code = NativeMethods.GetJobChange(page.Get(), job: job, index: index, out var change);
        NativeCall.ThrowIfErrorCode(code);
        return Facts.GetChange(in change);
    }

    internal MissingInput ReadMissingInput(uint job, uint index)
    {
        var code = NativeMethods.GetMissingInput(page.Get(), job: job, index: index, out var missing);
        NativeCall.ThrowIfErrorCode(code);
        var facts = new LazyList<Accessor>(missing.FactWithoutMatchCount, ReadFact);
        return new MissingInput(Facts.GetInputName(missing.Input), facts);

        Accessor ReadFact(uint factIndex)
        {
            var factCode = NativeMethods.GetFactWithoutMatch(
                page.Get(),
                job: job,
                missingInput: index,
                index: factIndex,
                out var key);
            NativeCall.ThrowIfErrorCode(factCode);
            return Facts.GetKey(key)
                .ToFact();
        }
    }

    internal JobReference ReadJobAbove(uint job, uint index)
    {
        var code = NativeMethods.GetJobAbove(page.Get(), job: job, index: index, out var above);
        NativeCall.ThrowIfErrorCode(code);
        return Facts.GetJob(in above);
    }
}

/// <summary>A row of a page of jobs.</summary>
internal readonly struct JobRow(JobPage page, uint index)
{
    internal JobReference Job
    {
        get
        {
            var job = Read();
            return page.Facts.GetJob(in job.Job);
        }
    }

    internal JobStates States => new(Read().States);

    internal StaleReasons Reasons => new(Read().Reasons);

    internal string? Error => ToText(Read().Error);

    internal string? ErrorDetails => ToText(Read().ErrorDetails);

    internal IReadOnlyList<InputChange> Changes
    {
        get
        {
            var (jobs, job) = (page, index);
            return new LazyList<InputChange>(Read().ChangeCount, change => jobs.ReadChange(job: job, index: change));
        }
    }

    internal IReadOnlyList<MissingInput> MissingInputs
    {
        get
        {
            var (jobs, job) = (page, index);
            return new LazyList<MissingInput>(
                Read().MissingInputCount,
                input => jobs.ReadMissingInput(job: job, index: input));
        }
    }

    internal IReadOnlyList<JobReference> JobsAbove
    {
        get
        {
            var (jobs, job) = (page, index);
            return new LazyList<JobReference>(
                Read().JobAboveCount,
                above => jobs.ReadJobAbove(job: job, index: above));
        }
    }

    /// <summary>The key of the anchor fact, or null if the rule has no anchor.</summary>
    internal RowLocation? Anchor
    {
        get
        {
            var job = Read();
            return page.Facts.FindAnchor(in job.Job);
        }
    }

    internal Inputs<TInputs> GetInputs<TInputs>() where TInputs : notnull
    {
        var job = Read();
        var inputs = page.Facts.GetInputs(in job.Job);
        return new Inputs<TInputs>(inputs);
    }

    private NativeJob Read()
    {
        if (page is null)
        {
            throw new InvalidOperationException("The job is not initialized.");
        }
        return page.ReadJob(index);
    }

    private string? ToText(NativeText text)
    {
        var copy = text.ToOptionalString();
        GC.KeepAlive(page);
        return copy;
    }
}
