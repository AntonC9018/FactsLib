using FactsLib.Native;

namespace FactsLib;

/// <summary>A function of the engine that opens a query of jobs.</summary>
#pragma warning disable CR1000 // The engine decides the parameters.
internal delegate FactsErrorCode OpenJobQuery(
    PartitionHandle partition,
    NativeRuleId rule,
    FactsJobStates states,
    nint filter,
    out nint query,
    out NativeError error);
#pragma warning restore CR1000

/// <summary>How much a query reads about each job.</summary>
/// <param name="Name">The method that the host calls.</param>
/// <param name="Open">Opens the query in the engine.</param>
internal sealed record JobQuery(string Name, OpenJobQuery Open)
{
    internal static JobQuery Status { get; } = new(nameof(Partition.QueryJobs), NativeMethods.QueryJobs);

    internal static JobQuery Details { get; } = new(
        nameof(Partition.QueryJobDetails),
        NativeMethods.QueryJobDetails);
}

/// <summary>The jobs that a query is about.</summary>
/// <param name="Rule">Their rule, or null for all rules.</param>
/// <param name="Filter">Checks the key of the anchor fact.</param>
internal readonly record struct JobSelection(RuleSchema? Rule, CompiledFilter Filter = default)
{
    internal NativeRuleId RuleId => Rule?.NativeId ?? NativeMethods.AllRules;

    internal NativeFilter CompileFilter(EngineHandle engine)
    {
        if (Rule?.FindAnchor() is not { } anchor)
        {
            return default;
        }
        return FilterCompiler.Compile(engine, anchor.Kind, Filter.Engine);
    }

    /// <summary>Returns the part of the filter that the library checks, or null if there is none.</summary>
    /// <param name="findAnchor">Returns the key of the anchor fact of a result.</param>
    internal Func<uint, bool>? FindLibraryFilter(Func<uint, RowLocation?> findAnchor)
    {
        if (Filter.Library is not { } library)
        {
            return null;
        }
        return row => findAnchor(row) is { } anchor && library.Matches(anchor);
    }
}
