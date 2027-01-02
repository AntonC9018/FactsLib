using FactsLib.Native;

namespace FactsLib;

/// <summary>Something that the host disposes to say that it no longer reads the data that came from it.</summary>
internal interface IDataOwner
{
    void ThrowIfClosed();
}

/// <summary>
/// Facts in native memory, which stays until nothing refers to this. Disposing the owner only makes reading it an
/// error, so a read needs no lock, and can never find the memory freed.
/// </summary>
/// <param name="data">The facts.</param>
/// <param name="owner">What they came from. Reading is an error once it is closed.</param>
/// <param name="memory">The memory that the facts are a part of.</param>
internal sealed class NativeData(nint data, IDataOwner owner, MemoryHandle memory)
{
    private readonly MemoryHandle _memory = memory;

    /// <summary>Wraps memory that has only facts.</summary>
    internal static NativeData From(FactsHandle facts, IDataOwner owner) =>
        new(facts.DangerousGetHandle(), owner, facts);

    internal void CheckAlive() => owner.ThrowIfClosed();

    /// <summary>
    /// Returns the memory. The caller must call <see cref="GC.KeepAlive" /> with this object after reading.
    /// </summary>
    internal nint Get()
    {
        CheckAlive();
        return data;
    }

    /// <summary>Copies a text of this memory while it is still there. Returns null if it is empty.</summary>
    internal string? ToText(NativeText text)
    {
        var copy = text.ToOptionalString();
        GC.KeepAlive(this);
        return copy;
    }
}

/// <summary>Facts of one kind in native memory: a page of query results, or what the jobs of a chunk read.</summary>
/// <param name="data">The memory.</param>
/// <param name="rowSet">Which of the facts in it.</param>
/// <param name="kindSchema">Their kind.</param>
/// <param name="hasOnlyKeys">Whether the facts have no other properties than those of the key.</param>
internal sealed class DataPage(NativeData data, uint rowSet, KindSchema kindSchema, bool hasOnlyKeys = false)
{
    internal KindSchema KindSchema { get; } = kindSchema;

    internal uint RowSet { get; } = rowSet;

    internal bool HasOnlyKeys { get; } = hasOnlyKeys;

    /// <summary>The properties that a row has.</summary>
    internal ReadOnlySpan<PropertySchema> Properties =>
        HasOnlyKeys ? KindSchema.KeyProperties : KindSchema.AllProperties;

    internal void CheckReadable(NativePropertyId property)
    {
        if (!HasOnlyKeys)
        {
            return;
        }
        var schema = KindSchema.AllProperties[(int) property.Number];
        if (!schema.IsKey)
        {
            var message = $"'{schema.Name}' of '{KindSchema.Name}' cannot be read here, because this is only a key.";
            throw new InvalidOperationException(message);
        }
    }

    internal void CheckAlive() => data.CheckAlive();

    /// <summary>
    /// Returns the native data. The caller must call <see cref="GC.KeepAlive" /> with this page after reading.
    /// </summary>
    internal nint GetData() => data.Get();

    internal uint GetRowCount()
    {
        var code = NativeMethods.RowCount(GetData(), rowSet: RowSet, count: out var count);
        GC.KeepAlive(this);
        NativeCall.ThrowIfErrorCode(code);
        return count;
    }
}
