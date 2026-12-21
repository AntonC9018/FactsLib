using FactsLib.Native;

namespace FactsLib;

/// <summary>Counts of changes saved by a <see cref="ChangeSet" />.</summary>
public readonly record struct ChangeCounts(int Added, int Changed, int Retracted, int Unchanged);

// Collects changes; Save writes them in one transaction.
// Each overload takes the same thing in a different form, so CR1001 does not apply.
#pragma warning disable CR1001
/// <summary>Collects input fact changes and saves them in one transaction.</summary>
public sealed class ChangeSet : IDisposable
{
    private readonly Lock _gate = new();
    private nint _handle;
    private nint _batch;
    // Saving needs the partition open, and it closes once nothing refers to it.
    private readonly Partition _partition;
    private readonly SchemaModel _schema;
    private int _activeMutations;
    private int _inFlightSaves;
    private bool _disposeRequested;

    internal ChangeSet(nint handle, nint batch, Partition partition)
    {
        _handle = handle;
        _batch = batch;
        _partition = partition;
        _schema = partition.Engine.Schema;
    }

    /// <summary>Frees native handles if <see cref="Dispose" /> was not called.</summary>
    ~ChangeSet()
    {
        // Finalizer runs only once unreachable, so no thread can mutate or save concurrently.
        var batch = Interlocked.Exchange(location1: ref _batch, value: 0);
        var handle = Interlocked.Exchange(location1: ref _handle, value: 0);
        FreeHandles(batch: batch, handle: handle);
    }

    /// <summary>Records a single fact.</summary>
    public void Record<TFact>(TFact fact, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(fact);
        Change(
            Operation.Record,
            fact,
            note,
            static (changes, item) => changes.AddObject(changes._schema.RequireKindByType(typeof(TFact)), item));
    }

    /// <summary>Records a fact with optional extra properties.</summary>
    public void Record<TFact>(Fact<TFact> fact, string? note = null) where TFact : notnull
    {
        Change(Operation.Record, fact, note, static (changes, item) => changes.AddFact(item));
    }

    /// <summary>Records an untyped fact.</summary>
    public void Record(Fact fact, string? note = null)
    {
        Change(Operation.Record, fact, note, static (changes, item) => changes.AddFact(item));
    }

    /// <summary>Records multiple facts.</summary>
    public void RecordRange<TFact>(IEnumerable<TFact> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        Change(Operation.Record, facts, note, static (changes, items) => changes.AddObjects(items));
    }

    /// <summary>Records multiple facts with optional extra properties.</summary>
    public void RecordRange<TFact>(IEnumerable<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        Change(Operation.Record, facts, note, static (changes, items) => changes.AddFacts(items));
    }

    /// <summary>Records multiple untyped facts.</summary>
    public void RecordRange(IEnumerable<Fact> facts, string? note = null)
    {
        ArgumentNullException.ThrowIfNull(facts);
        Change(Operation.Record, facts, note, static (changes, items) => changes.AddFacts(items));
    }

    /// <summary>Records multiple facts from a span.</summary>
    public void RecordRange<TFact>(ReadOnlySpan<TFact> facts, string? note = null) where TFact : notnull
    {
        Change(Operation.Record, facts, note, static (changes, items) => changes.AddObjects(items));
    }

    /// <summary>Records multiple facts with optional extra properties from a span.</summary>
    public void RecordRange<TFact>(ReadOnlySpan<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        Change(Operation.Record, facts, note, static (changes, items) => changes.AddFacts(items));
    }

    /// <summary>Records multiple untyped facts from a span.</summary>
    public void RecordRange(ReadOnlySpan<Fact> facts, string? note = null)
    {
        Change(Operation.Record, facts, note, static (changes, items) => changes.AddFacts(items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" />.</summary>
    public void Rescan<TFact>(IEnumerable<TFact> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        ReplaceAll(
            facts,
            note,
            static changes => changes._schema.RequireKindByType(typeof(TFact)),
            static (changes, items) => changes.AddObjects(items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" />.</summary>
    public void Rescan<TFact>(IEnumerable<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        ReplaceAll(
            facts,
            note,
            static changes => changes._schema.RequireKindByType(typeof(TFact)),
            static (changes, items) => changes.AddFacts(items));
    }

    /// <summary>Replaces all current input facts of <paramref name="kind" />.</summary>
    public void Rescan(FactKind kind, IEnumerable<Fact> facts, string? note = null)
    {
        ArgumentNullException.ThrowIfNull(facts);
        ReplaceAll(
            facts,
            note,
            changes => changes._schema.RequireOwned(kind),
            static (changes, items) => changes.AddFacts(items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" /> from a span.</summary>
    public void Rescan<TFact>(ReadOnlySpan<TFact> facts, string? note = null) where TFact : notnull
    {
        ReplaceAll(
            facts,
            note,
            static changes => changes._schema.RequireKindByType(typeof(TFact)),
            static (changes, items) => changes.AddObjects(items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" /> from a span.</summary>
    public void Rescan<TFact>(ReadOnlySpan<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        ReplaceAll(
            facts,
            note,
            static changes => changes._schema.RequireKindByType(typeof(TFact)),
            static (changes, items) => changes.AddFacts(items));
    }

    /// <summary>Replaces all current input facts of <paramref name="kind" /> from a span.</summary>
    public void Rescan(FactKind kind, ReadOnlySpan<Fact> facts, string? note = null)
    {
        ReplaceAll(
            facts,
            note,
            changes => changes._schema.RequireOwned(kind),
            static (changes, items) => changes.AddFacts(items));
    }

    /// <summary>Retracts the fact identified by <paramref name="key" />.</summary>
    public void Retract<TKey>(TKey key, string? note = null) where TKey : IFactKey
    {
        Change(Operation.Retract, key, note, static (changes, item) => changes.AddKey(item));
    }

    /// <summary>Retracts the facts identified by <paramref name="keys" />.</summary>
    public void RetractRange<TKey>(IEnumerable<TKey> keys, string? note = null) where TKey : IFactKey
    {
        ArgumentNullException.ThrowIfNull(keys);
        Change(Operation.Retract, keys, note, static (changes, items) => changes.AddKeys(items));
    }

    /// <summary>Retracts the facts identified by <paramref name="keys" />.</summary>
    public void RetractRange<TKey>(ReadOnlySpan<TKey> keys, string? note = null) where TKey : IFactKey
    {
        Change(Operation.Retract, keys, note, static (changes, items) => changes.AddKeys(items));
    }

    /// <summary>Saves all pending changes in one transaction.</summary>
    public async Task<ChangeCounts> Save(CancellationToken ct)
    {
        nint handle;
        lock (_gate)
        {
            ThrowIfDisposedLocked();
            if (_inFlightSaves > 0)
            {
                throw new InvalidOperationException("A save is already in progress on this change set.");
            }
            if (_activeMutations > 0)
            {
                throw new InvalidOperationException("Cannot call Save while another operation is in progress on this change set.");
            }
            ct.ThrowIfCancellationRequested();
            _inFlightSaves++;
            handle = _handle;
        }

        try
        {
            return await Task.Run(
                    () =>
                    {
                        using var cancel = NativeCancelScope.Create(ct);
                        var code = NativeMethods.ChangeSetSave(handle, cancel.Handle, out var counts, out var error);
                        NativeCall.ThrowIfError(code, in error, ct);
                        return new ChangeCounts(
                            Added: checked((int) counts.Added),
                            Changed: checked((int) counts.Changed),
                            Retracted: checked((int) counts.Retracted),
                            Unchanged: checked((int) counts.Unchanged));
                    },
                    ct)
                .ConfigureAwait(false);
        }
        finally
        {
            ReleaseSave();
        }
    }

    /// <summary>Frees the native change set and reusable batch buffers.</summary>
    public void Dispose()
    {
        nint batch;
        nint handle;
        lock (_gate)
        {
            if (_disposeRequested)
            {
                return;
            }
            _disposeRequested = true;
            TakeHandlesIfIdleLocked(batch: out batch, handle: out handle);
        }
        FreeHandles(batch: batch, handle: handle);
        GC.SuppressFinalize(this);
    }

    private delegate void BatchWriter<TItems>(ChangeSet changes, TItems items)
        where TItems : allows ref struct;

    private enum Operation
    {
        Record,
        Retract,
        Rescan,
    }

    private ref struct MutationScope
    {
        private readonly ChangeSet _changes;

        internal MutationScope(ChangeSet changes)
        {
            _changes = changes;
        }

        public void Dispose()
        {
            _changes.ExitMutation();
        }
    }

    private void Change<TItems>(
        Operation operation,
        TItems items,
        string? note,
        BatchWriter<TItems> write)
        where TItems : allows ref struct
    {
        using var mutation = BeginMutation();
        NativeMethods.BatchClear(_batch);
        write(this, items);
        Commit(operation, note);
    }

    private void ReplaceAll<TItems>(
        TItems items,
        string? note,
        Func<ChangeSet, KindSchema> requireKind,
        BatchWriter<TItems> write)
        where TItems : allows ref struct
    {
        using var mutation = BeginMutation();
        var kind = requireKind(this);
        NativeMethods.BatchClear(_batch);
        write(this, items);
        Commit(Operation.Rescan, note, rescanKindId: kind.NativeId);
    }

    private void ThrowIfDisposedLocked()
    {
        ObjectDisposedException.ThrowIf(_disposeRequested || _handle == 0, this);
        _partition.Engine.ThrowIfDisposed();
    }

    private void ReleaseSave()
    {
        nint batch = 0;
        nint handle = 0;
        lock (_gate)
        {
            _inFlightSaves--;
            if (_disposeRequested)
            {
                TakeHandlesIfIdleLocked(batch: out batch, handle: out handle);
            }
        }
        FreeHandles(batch: batch, handle: handle);
    }

    private MutationScope BeginMutation()
    {
        lock (_gate)
        {
            ThrowIfDisposedLocked();
            if (_inFlightSaves > 0)
            {
                throw new InvalidOperationException("Cannot modify a ChangeSet while Save is in progress.");
            }
            if (_activeMutations > 0)
            {
                throw new InvalidOperationException("Cannot modify a ChangeSet while another operation is in progress on this change set.");
            }
            _activeMutations++;
        }
        return new MutationScope(this);
    }

    private void ExitMutation()
    {
        nint batch = 0;
        nint handle = 0;
        lock (_gate)
        {
            _activeMutations--;
            if (_disposeRequested)
            {
                TakeHandlesIfIdleLocked(batch: out batch, handle: out handle);
            }
        }
        FreeHandles(batch: batch, handle: handle);
    }

    private void TakeHandlesIfIdleLocked(out nint batch, out nint handle)
    {
        if (_activeMutations == 0 && _inFlightSaves == 0)
        {
            batch = _batch;
            _batch = 0;
            handle = _handle;
            _handle = 0;
        }
        else
        {
            batch = 0;
            handle = 0;
        }
    }

    private static void FreeHandles(nint batch, nint handle)
    {
        if (batch != 0)
        {
            NativeMethods.BatchFree(batch);
        }
        if (handle != 0)
        {
            NativeMethods.ChangeSetFree(handle);
        }
    }

    private void AddObjects<TFact>(IEnumerable<TFact> facts) where TFact : notnull
    {
        var kind = _schema.RequireKindByType(typeof(TFact));
        var target = new BatchRowTarget(_batch, kind);
        foreach (var fact in facts)
        {
            AddObject(kind, fact, target);
        }
    }

    private void AddObjects<TFact>(ReadOnlySpan<TFact> facts) where TFact : notnull
    {
        var kind = _schema.RequireKindByType(typeof(TFact));
        var target = new BatchRowTarget(_batch, kind);
        foreach (var fact in facts)
        {
            AddObject(kind, fact, target);
        }
    }

    private void AddObject<TFact>(KindSchema kind, TFact fact) where TFact : notnull =>
        AddObject(kind, fact, new BatchRowTarget(_batch, kind));

    private void AddObject<TFact>(KindSchema kind, TFact fact, BatchRowTarget target) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(fact);
        var code = NativeMethods.BatchAdd(_batch, kind.NativeId, out var error);
        NativeCall.ThrowIfError(code, in error);
        kind.WriteObject(fact, target);
    }

    private void AddFacts<TFact>(IEnumerable<TFact> facts) where TFact : struct, IBufferedFact
    {
        foreach (var fact in facts)
        {
            AddFact(fact);
        }
    }

    private void AddFacts<TFact>(ReadOnlySpan<TFact> facts) where TFact : struct, IBufferedFact
    {
        foreach (var fact in facts)
        {
            AddFact(fact);
        }
    }

    private void AddFact<TFact>(TFact fact) where TFact : struct, IBufferedFact
    {
        var buffer = fact.RequireBuffer();
        _schema.EnsureKindOwned(buffer.Kind);
        buffer.WriteFactToBatch(_batch);
    }

    private void AddKeys<TKey>(IEnumerable<TKey> keys) where TKey : IFactKey
    {
        foreach (var key in keys)
        {
            AddKey(key);
        }
    }

    private void AddKeys<TKey>(ReadOnlySpan<TKey> keys) where TKey : IFactKey
    {
        foreach (var key in keys)
        {
            AddKey(key);
        }
    }

    private void AddKey<TKey>(TKey key) where TKey : IFactKey
    {
        if (key is null)
        {
            throw new ArgumentNullException(nameof(key));
        }
        key.WriteToBatch(_schema, _batch);
    }

    private unsafe void Commit(Operation operation, string? note, uint rescanKindId = 0)
    {
        using var utf8 = new Utf8Text(note ?? string.Empty, stackalloc byte[Utf8Text.ScratchSize]);
        fixed (byte* ptr = utf8.Bytes)
        {
            var noteText = NativeText.FromBytes(ptr, utf8.Bytes.Length);
            FactsErrorCode code;
            NativeError error;
            switch (operation)
            {
                case Operation.Record:
                    code = NativeMethods.ChangeSetRecord(
                        changes: _handle,
                        facts: _batch,
                        noteText,
                        out error);
                    break;
                case Operation.Retract:
                    code = NativeMethods.ChangeSetRetract(
                        changes: _handle,
                        keys: _batch,
                        noteText,
                        out error);
                    break;
                case Operation.Rescan:
                    code = NativeMethods.ChangeSetRescan(
                        changes: _handle,
                        kind: rescanKindId,
                        facts: _batch,
                        noteText,
                        out error);
                    break;
                default:
                    throw new InvalidOperationException("Unknown operation.");
            }
            NativeCall.ThrowIfError(code, in error);
        }
    }
}
#pragma warning restore CR1001
