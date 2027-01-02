using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// The facts and jobs that are reachable from some facts, following what each job reads and outputs. Pass it
/// to <see cref="ExecuteAllOptions.Closure" /> to run only the jobs in it.
/// </summary>
/// <remarks>
/// It is worked out again for each rule, so it also has what the run made just before. A key of a fact that never
/// existed leads to nothing.
/// </remarks>
public sealed class Closure
{
    private readonly FactKey[] _startKeys;
    private readonly FactsDirection _direction;

    private Closure(FactKey[] startKeys, FactsDirection direction)
    {
        _startKeys = startKeys;
        _direction = direction;
    }

    /// <summary>Everything that is made from a fact, directly or through other facts.</summary>
    public static Closure Downstream<TKey>(TKey key) where TKey : IFactKey => Downstream([key]);

    /// <summary>Everything that is made from any of these facts, directly or through other facts.</summary>
    /// <param name="keys">Their keys, which are copied. Keys of several kinds can be in a list of <see cref="FactKey" />.</param>
    public static Closure Downstream<TKey>(IEnumerable<TKey> keys) where TKey : IFactKey =>
        new(Copy(keys), FactsDirection.Downstream);

    /// <summary>Everything that a fact is made from, directly or through other facts.</summary>
    public static Closure Upstream<TKey>(TKey key) where TKey : IFactKey => Upstream([key]);

    /// <summary>Everything that any of these facts is made from, directly or through other facts.</summary>
    /// <inheritdoc cref="Downstream{TKey}(IEnumerable{TKey})" path="/param" />
    public static Closure Upstream<TKey>(IEnumerable<TKey> keys) where TKey : IFactKey =>
        new(Copy(keys), FactsDirection.Upstream);

    private static FactKey[] Copy<TKey>(IEnumerable<TKey> keys) where TKey : IFactKey
    {
        ArgumentNullException.ThrowIfNull(keys);
        return
        [
            .. keys.Select(static key =>
            {
                if (key is null)
                {
                    throw new ArgumentException(message: "A key is null.", paramName: nameof(keys));
                }
                return key.Copy();
            }),
        ];
    }

    /// <summary>Calls <paramref name="use" /> with the closure, which is freed when it returns.</summary>
    internal unsafe FactsErrorCode Use(FactsEngine engine, UseNative use, out NativeError error)
    {
        var code = NativeMethods.BatchCreate(engine.RequireHandle(), out var batch, out error);
        NativeCall.ThrowIfError(code, in error);
        try
        {
            new FactBatch(batch, engine.Schema).AddKeys<FactKey>(_startKeys);
            var closure = new NativeClosure
            {
                StartKeys = batch,
                Direction = _direction,
            };
            return use(&closure, out error);
        }
        finally
        {
            NativeMethods.BatchFree(batch);
        }
    }

    internal unsafe delegate FactsErrorCode UseNative(NativeClosure* closure, out NativeError error);
}
