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
    private readonly SchemaModel _schema;
    private int _activeMutations;
    private int _inFlightSaves;
    private bool _disposeRequested;

    internal ChangeSet(nint handle, nint batch, SchemaModel schema)
    {
        _handle = handle;
        _batch = batch;
        _schema = schema;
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
        RecordBatch<TFact, TFact>(
            fact,
            note,
            static (changes, kind, item) => changes.AddObject(kind, item));
    }

    /// <summary>Records a fact with optional extra properties.</summary>
    public void Record<TFact>(Fact<TFact> fact, string? note = null) where TFact : notnull
    {
        RecordFact(fact, note);
    }

    /// <summary>Records an untyped fact.</summary>
    public void Record(Fact fact, string? note = null)
    {
        RecordFact(fact, note);
    }

    /// <summary>Records multiple facts.</summary>
    public void RecordRange<TFact>(IEnumerable<TFact> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        RecordBatch<TFact, IEnumerable<TFact>>(
            facts,
            note,
            static (changes, kind, items) => changes.AddObjects(kind, items));
    }

    /// <summary>Records multiple facts with optional extra properties.</summary>
    public void RecordRange<TFact>(IEnumerable<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        RecordFacts(
            facts,
            note,
            static (changes, items) => changes.AddFactBuffers(items));
    }

    /// <summary>Records multiple untyped facts.</summary>
    public void RecordRange(IEnumerable<Fact> facts, string? note = null)
    {
        ArgumentNullException.ThrowIfNull(facts);
        RecordFacts(
            facts,
            note,
            static (changes, items) => changes.AddFactBuffers(items));
    }

    /// <summary>Records multiple facts from a span.</summary>
    public void RecordRange<TFact>(ReadOnlySpan<TFact> facts, string? note = null) where TFact : notnull
    {
        RecordBatch<TFact, ReadOnlySpan<TFact>>(
            facts,
            note,
            static (changes, kind, items) => changes.AddObjects(kind, items));
    }

    /// <summary>Records multiple facts with optional extra properties from a span.</summary>
    public void RecordRange<TFact>(ReadOnlySpan<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        RecordFacts(
            facts,
            note,
            static (changes, items) => changes.AddFactBuffers(items));
    }

    /// <summary>Records multiple untyped facts from a span.</summary>
    public void RecordRange(ReadOnlySpan<Fact> facts, string? note = null)
    {
        RecordFacts(
            facts,
            note,
            static (changes, items) => changes.AddFactBuffers(items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" />.</summary>
    public void Rescan<TFact>(IEnumerable<TFact> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        RescanBatch<TFact, IEnumerable<TFact>>(
            facts,
            note,
            static (changes, kind, items) => changes.AddObjects(kind, items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" />.</summary>
    public void Rescan<TFact>(IEnumerable<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        RescanBatch<TFact, IEnumerable<Fact<TFact>>>(
            facts,
            note,
            static (changes, _, items) => changes.AddFactBuffers(items));
    }

    /// <summary>Replaces all current input facts of <paramref name="kind" />.</summary>
    public void Rescan(FactKind kind, IEnumerable<Fact> facts, string? note = null)
    {
        ArgumentNullException.ThrowIfNull(facts);
        RescanFacts(
            kind,
            facts,
            note,
            static (changes, items) => changes.AddFactBuffers(items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" /> from a span.</summary>
    public void Rescan<TFact>(ReadOnlySpan<TFact> facts, string? note = null) where TFact : notnull
    {
        RescanBatch<TFact, ReadOnlySpan<TFact>>(
            facts,
            note,
            static (changes, kind, items) => changes.AddObjects(kind, items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" /> from a span.</summary>
    public void Rescan<TFact>(ReadOnlySpan<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        RescanBatch<TFact, ReadOnlySpan<Fact<TFact>>>(
            facts,
            note,
            static (changes, _, items) => changes.AddFactBuffers(items));
    }

    /// <summary>Replaces all current input facts of <paramref name="kind" /> from a span.</summary>
    public void Rescan(FactKind kind, ReadOnlySpan<Fact> facts, string? note = null)
    {
        RescanFacts(
            kind,
            facts,
            note,
            static (changes, items) => changes.AddFactBuffers(items));
    }

    /// <summary>Retracts the fact identified by <paramref name="key" />.</summary>
    public void Retract<TKey>(TKey key, string? note = null) where TKey : IFactKey
    {
        RetractKeys(
            key,
            note,
            static (changes, item) => changes.WriteKey(item));
    }

    /// <summary>Retracts the facts identified by <paramref name="keys" />.</summary>
    public void RetractRange<TKey>(IEnumerable<TKey> keys, string? note = null) where TKey : IFactKey
    {
        ArgumentNullException.ThrowIfNull(keys);
        RetractKeys(
            keys,
            note,
            static (changes, items) => changes.WriteKeys(items));
    }

    /// <summary>Retracts the facts identified by <paramref name="keys" />.</summary>
    public void RetractRange<TKey>(ReadOnlySpan<TKey> keys, string? note = null) where TKey : IFactKey
    {
        RetractKeys(
            keys,
            note,
            static (changes, items) => changes.WriteKeys(items));
    }

    /// <summary>Saves all pending changes in one transaction.</summary>
    public async Task<ChangeCounts> Save(CancellationToken ct)
    {
        nint handle;
        lock (_gate)
        {
            ObjectDisposedException.ThrowIf(_disposeRequested || _handle == 0, this);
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
                        NativeCall.ThrowIfError(code, in error);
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

    private delegate void BatchWriter<TSource>(ChangeSet changes, TSource items)
        where TSource : allows ref struct;

    private delegate void KindedBatchWriter<TSource>(ChangeSet changes, KindSchema kind, TSource items)
        where TSource : allows ref struct;

    private enum CommitKind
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

    private void RecordBatch<TFact, TSource>(
        TSource facts,
        string? note,
        KindedBatchWriter<TSource> write)
        where TFact : notnull
        where TSource : allows ref struct
    {
        using var mutation = BeginMutation();
        var kind = RequireKindForType<TFact>();
        NativeMethods.BatchClear(_batch);
        write(this, kind, facts);
        Commit(CommitKind.Record, note);
    }

    private void RecordFacts<TSource>(TSource facts, string? note, BatchWriter<TSource> write)
        where TSource : allows ref struct
    {
        using var mutation = BeginMutation();
        NativeMethods.BatchClear(_batch);
        write(this, facts);
        Commit(CommitKind.Record, note);
    }

    private void RecordFact<TFact>(Fact<TFact> fact, string? note) where TFact : notnull
    {
        using var mutation = BeginMutation();
        RecordBuffer(fact.RequireBuffer(), note);
    }

    private void RecordFact(Fact fact, string? note)
    {
        using var mutation = BeginMutation();
        RecordBuffer(fact.RequireBuffer(), note);
    }

    private void RecordBuffer(FactRowBuffer buffer, string? note)
    {
        EnsureKindOwned(buffer.Kind);
        NativeMethods.BatchClear(_batch);
        buffer.WriteFactToBatch(_batch);
        Commit(CommitKind.Record, note);
    }

    private void RescanBatch<TFact, TSource>(
        TSource facts,
        string? note,
        KindedBatchWriter<TSource> write)
        where TFact : notnull
        where TSource : allows ref struct
    {
        using var mutation = BeginMutation();
        var kind = RequireKindForType<TFact>();
        NativeMethods.BatchClear(_batch);
        write(this, kind, facts);
        Commit(CommitKind.Rescan, note, rescanKindId: kind.NativeId);
    }

    private void RescanFacts<TSource>(
        FactKind kind,
        TSource facts,
        string? note,
        BatchWriter<TSource> write)
        where TSource : allows ref struct
    {
        using var mutation = BeginMutation();
        var schema = kind.RequireSchema();
        EnsureKindOwned(schema);
        NativeMethods.BatchClear(_batch);
        write(this, facts);
        Commit(CommitKind.Rescan, note, rescanKindId: schema.NativeId);
    }

    private void RetractKeys<TSource>(TSource keys, string? note, BatchWriter<TSource> write)
        where TSource : allows ref struct
    {
        using var mutation = BeginMutation();
        NativeMethods.BatchClear(_batch);
        write(this, keys);
        Commit(CommitKind.Retract, note);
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
            ObjectDisposedException.ThrowIf(_disposeRequested || _handle == 0, this);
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

    private KindSchema RequireKindForType<TFact>() where TFact : notnull
    {
        if (!_schema.TryGetKindByType(typeof(TFact), out var kind))
        {
            var message = $"Type '{typeof(TFact).FullName}' is not a declared fact kind on this engine.";
            throw new ArgumentException(message);
        }
        return kind;
    }

    private void EnsureKindOwned(KindSchema kind)
    {
        if (!ReferenceEquals(objA: kind.OwnerSchema, objB: _schema))
        {
            var message = $"Fact kind '{kind.Name}' does not belong to this engine.";
            throw new ArgumentException(message);
        }
    }

    private void AddObject<TFact>(KindSchema kind, TFact fact) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(fact);
        AddObjectToBatch(kind, fact);
    }

    private void AddObjects<TFact>(KindSchema kind, IEnumerable<TFact> facts) where TFact : notnull
    {
        foreach (var fact in facts)
        {
            AddObject(kind, fact);
        }
    }

    private void AddObjects<TFact>(KindSchema kind, ReadOnlySpan<TFact> facts) where TFact : notnull
    {
        foreach (var fact in facts)
        {
            AddObject(kind, fact);
        }
    }

    private void AddFactBuffers<TFact>(IEnumerable<Fact<TFact>> facts) where TFact : notnull
    {
        foreach (var fact in facts)
        {
            AddFactBuffer(fact.RequireBuffer());
        }
    }

    private void AddFactBuffers<TFact>(ReadOnlySpan<Fact<TFact>> facts) where TFact : notnull
    {
        foreach (var fact in facts)
        {
            AddFactBuffer(fact.RequireBuffer());
        }
    }

    private void AddFactBuffers(IEnumerable<Fact> facts)
    {
        foreach (var fact in facts)
        {
            AddFactBuffer(fact.RequireBuffer());
        }
    }

    private void AddFactBuffers(ReadOnlySpan<Fact> facts)
    {
        foreach (var fact in facts)
        {
            AddFactBuffer(fact.RequireBuffer());
        }
    }

    private void AddFactBuffer(FactRowBuffer buffer)
    {
        EnsureKindOwned(buffer.Kind);
        buffer.WriteFactToBatch(_batch);
    }

    private void AddObjectToBatch<TFact>(KindSchema kind, TFact fact) where TFact : notnull
    {
        NativeCall.ThrowIfErrorCode(NativeMethods.BatchAdd(_batch, kind.NativeId));
        var target = new BatchRowTarget(_batch, kind);
        kind.WriteObject(fact, target);
    }

    private void WriteKeys<TKey>(IEnumerable<TKey> keys) where TKey : IFactKey
    {
        foreach (var key in keys)
        {
            WriteKey(key);
        }
    }

    private void WriteKeys<TKey>(ReadOnlySpan<TKey> keys) where TKey : IFactKey
    {
        foreach (var key in keys)
        {
            WriteKey(key);
        }
    }

    private void WriteKey<TKey>(TKey key) where TKey : IFactKey
    {
        if (key is null)
        {
            throw new ArgumentNullException(nameof(key));
        }
        if (key is IRetractableKey retractable)
        {
            retractable.WriteToBatch(_schema, _batch);
            return;
        }
        var message = $"Key type '{typeof(TKey).FullName}' is not supported.";
        throw new ArgumentException(message);
    }

    private unsafe void Commit(CommitKind kind, string? note, uint rescanKindId = 0)
    {
        var noteBytes = NativeCall.ToUtf8Bytes(note);
        fixed (byte* ptr = noteBytes)
        {
            var noteText = NativeText.FromBytes(ptr, noteBytes.Length);
            FactsErrorCode code;
            NativeError error;
            switch (kind)
            {
                case CommitKind.Record:
                    code = NativeMethods.ChangeSetRecord(
                        changes: _handle,
                        facts: _batch,
                        noteText,
                        out error);
                    break;
                case CommitKind.Retract:
                    code = NativeMethods.ChangeSetRetract(
                        changes: _handle,
                        keys: _batch,
                        noteText,
                        out error);
                    break;
                case CommitKind.Rescan:
                    code = NativeMethods.ChangeSetRescan(
                        changes: _handle,
                        kind: rescanKindId,
                        facts: _batch,
                        noteText,
                        out error);
                    break;
                default:
                    throw new InvalidOperationException("Unknown commit kind.");
            }
            NativeCall.ThrowIfError(code, in error);
        }
    }
}
#pragma warning restore CR1001
