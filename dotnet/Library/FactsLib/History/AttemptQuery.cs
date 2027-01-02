using FactsLib.Native;

namespace FactsLib;

#pragma warning disable CR1000 // The engine decides the parameters.
/// <summary>A function of the engine that opens a query of the attempts of a rule.</summary>
internal delegate FactsErrorCode OpenAttemptQuery(
    PartitionHandle partition,
    NativeRuleId rule,
    nint filter,
    out nint query,
    out NativeError error);

/// <summary>A function of the engine that opens a query of the attempts of a run.</summary>
internal delegate FactsErrorCode OpenRunAttemptQuery(
    PartitionHandle partition,
    RunId run,
    out nint query,
    out NativeError error);
#pragma warning restore CR1000

/// <summary>How much a query reads about each attempt.</summary>
/// <param name="Name">The method that the host calls.</param>
/// <param name="OpenForRule">Opens the query of the attempts of a rule in the engine.</param>
/// <param name="OpenForRun">Opens the query of the attempts of a run in the engine.</param>
internal sealed record AttemptQuery(string Name, OpenAttemptQuery OpenForRule, OpenRunAttemptQuery OpenForRun)
{
    internal static AttemptQuery Records { get; } = new(
        nameof(Partition.QueryAttempts),
        NativeMethods.QueryAttempts,
        NativeMethods.QueryRunAttempts);

    internal static AttemptQuery Details { get; } = new(
        nameof(Partition.QueryAttemptDetails),
        NativeMethods.QueryAttemptDetails,
        NativeMethods.QueryRunAttemptDetails);
}
