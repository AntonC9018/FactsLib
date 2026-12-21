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
        EnterMutation();
        try
        {
            var kind = RequireKindForType<TFact>();
            NativeMethods.BatchClear(_batch);
            AddObjectToBatch(kind, fact);
            CommitRecord(note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Records a fact with optional extra properties.</summary>
    public void Record<TFact>(Fact<TFact> fact, string? note = null) where TFact : notnull
    {
        EnterMutation();
        try
        {
            var buffer = fact.RequireBuffer();
            EnsureKindOwned(buffer.Kind);
            NativeMethods.BatchClear(_batch);
            buffer.WriteFactToBatch(_batch);
            CommitRecord(note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Records an untyped fact.</summary>
    public void Record(Fact fact, string? note = null)
    {
        EnterMutation();
        try
        {
            var buffer = fact.RequireBuffer();
            EnsureKindOwned(buffer.Kind);
            NativeMethods.BatchClear(_batch);
            buffer.WriteFactToBatch(_batch);
            CommitRecord(note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Records multiple facts.</summary>
    public void RecordRange<TFact>(IEnumerable<TFact> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        EnterMutation();
        try
        {
            var kind = RequireKindForType<TFact>();
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                ArgumentNullException.ThrowIfNull(fact);
                AddObjectToBatch(kind, fact);
            }
            CommitRecord(note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Records multiple facts with optional extra properties.</summary>
    public void RecordRange<TFact>(IEnumerable<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        EnterMutation();
        try
        {
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                var buffer = fact.RequireBuffer();
                EnsureKindOwned(buffer.Kind);
                buffer.WriteFactToBatch(_batch);
            }
            CommitRecord(note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Records multiple untyped facts.</summary>
    public void RecordRange(IEnumerable<Fact> facts, string? note = null)
    {
        ArgumentNullException.ThrowIfNull(facts);
        EnterMutation();
        try
        {
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                var buffer = fact.RequireBuffer();
                EnsureKindOwned(buffer.Kind);
                buffer.WriteFactToBatch(_batch);
            }
            CommitRecord(note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Records multiple facts from a span.</summary>
    public void RecordRange<TFact>(ReadOnlySpan<TFact> facts, string? note = null) where TFact : notnull
    {
        EnterMutation();
        try
        {
            var kind = RequireKindForType<TFact>();
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                ArgumentNullException.ThrowIfNull(fact);
                AddObjectToBatch(kind, fact);
            }
            CommitRecord(note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Records multiple facts with optional extra properties from a span.</summary>
    public void RecordRange<TFact>(ReadOnlySpan<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        EnterMutation();
        try
        {
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                var buffer = fact.RequireBuffer();
                EnsureKindOwned(buffer.Kind);
                buffer.WriteFactToBatch(_batch);
            }
            CommitRecord(note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Records multiple untyped facts from a span.</summary>
    public void RecordRange(ReadOnlySpan<Fact> facts, string? note = null)
    {
        EnterMutation();
        try
        {
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                var buffer = fact.RequireBuffer();
                EnsureKindOwned(buffer.Kind);
                buffer.WriteFactToBatch(_batch);
            }
            CommitRecord(note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" />.</summary>
    public void Rescan<TFact>(IEnumerable<TFact> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        EnterMutation();
        try
        {
            var kind = RequireKindForType<TFact>();
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                ArgumentNullException.ThrowIfNull(fact);
                AddObjectToBatch(kind, fact);
            }
            CommitRescan(kind.NativeId, note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" />.</summary>
    public void Rescan<TFact>(IEnumerable<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        EnterMutation();
        try
        {
            var kind = RequireKindForType<TFact>();
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                var buffer = fact.RequireBuffer();
                EnsureKindOwned(buffer.Kind);
                buffer.WriteFactToBatch(_batch);
            }
            CommitRescan(kind.NativeId, note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Replaces all current input facts of <paramref name="kind" />.</summary>
    public void Rescan(FactKind kind, IEnumerable<Fact> facts, string? note = null)
    {
        ArgumentNullException.ThrowIfNull(facts);
        EnterMutation();
        try
        {
            var schema = kind.RequireSchema();
            EnsureKindOwned(schema);
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                var buffer = fact.RequireBuffer();
                EnsureKindOwned(buffer.Kind);
                buffer.WriteFactToBatch(_batch);
            }
            CommitRescan(schema.NativeId, note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" /> from a span.</summary>
    public void Rescan<TFact>(ReadOnlySpan<TFact> facts, string? note = null) where TFact : notnull
    {
        EnterMutation();
        try
        {
            var kind = RequireKindForType<TFact>();
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                ArgumentNullException.ThrowIfNull(fact);
                AddObjectToBatch(kind, fact);
            }
            CommitRescan(kind.NativeId, note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" /> from a span.</summary>
    public void Rescan<TFact>(ReadOnlySpan<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        EnterMutation();
        try
        {
            var kind = RequireKindForType<TFact>();
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                var buffer = fact.RequireBuffer();
                EnsureKindOwned(buffer.Kind);
                buffer.WriteFactToBatch(_batch);
            }
            CommitRescan(kind.NativeId, note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Replaces all current input facts of <paramref name="kind" /> from a span.</summary>
    public void Rescan(FactKind kind, ReadOnlySpan<Fact> facts, string? note = null)
    {
        EnterMutation();
        try
        {
            var schema = kind.RequireSchema();
            EnsureKindOwned(schema);
            NativeMethods.BatchClear(_batch);
            foreach (var fact in facts)
            {
                var buffer = fact.RequireBuffer();
                EnsureKindOwned(buffer.Kind);
                buffer.WriteFactToBatch(_batch);
            }
            CommitRescan(schema.NativeId, note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Retracts the fact identified by <paramref name="key" />.</summary>
    public void Retract<TKey>(TKey key, string? note = null) where TKey : IFactKey
    {
        EnterMutation();
        try
        {
            NativeMethods.BatchClear(_batch);
            WriteKey(key);
            CommitRetract(note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Retracts the facts identified by <paramref name="keys" />.</summary>
    public void RetractRange<TKey>(IEnumerable<TKey> keys, string? note = null) where TKey : IFactKey
    {
        ArgumentNullException.ThrowIfNull(keys);
        EnterMutation();
        try
        {
            NativeMethods.BatchClear(_batch);
            foreach (var key in keys)
            {
                WriteKey(key);
            }
            CommitRetract(note);
        }
        finally
        {
            ExitMutation();
        }
    }

    /// <summary>Retracts the facts identified by <paramref name="keys" />.</summary>
    public void RetractRange<TKey>(ReadOnlySpan<TKey> keys, string? note = null) where TKey : IFactKey
    {
        EnterMutation();
        try
        {
            NativeMethods.BatchClear(_batch);
            foreach (var key in keys)
            {
                WriteKey(key);
            }
            CommitRetract(note);
        }
        finally
        {
            ExitMutation();
        }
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

    private void EnterMutation()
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

    private void AddObjectToBatch<TFact>(KindSchema kind, TFact fact) where TFact : notnull
    {
        NativeCall.ThrowIfErrorCode(NativeMethods.BatchAdd(_batch, kind.NativeId));
        var target = new BatchRowTarget(_batch, kind);
        kind.WriteObject(fact, target);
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

    private unsafe void CommitRecord(string? note)
    {
        var noteBytes = NativeCall.ToUtf8Bytes(note);
        fixed (byte* ptr = noteBytes)
        {
            var noteText = NativeText.FromBytes(ptr, noteBytes.Length);
            var code = NativeMethods.ChangeSetRecord(
                changes: _handle,
                facts: _batch,
                noteText,
                out var error);
            NativeCall.ThrowIfError(code, in error);
        }
    }

    private unsafe void CommitRetract(string? note)
    {
        var noteBytes = NativeCall.ToUtf8Bytes(note);
        fixed (byte* ptr = noteBytes)
        {
            var noteText = NativeText.FromBytes(ptr, noteBytes.Length);
            var code = NativeMethods.ChangeSetRetract(
                changes: _handle,
                keys: _batch,
                noteText,
                out var error);
            NativeCall.ThrowIfError(code, in error);
        }
    }

    private unsafe void CommitRescan(uint kindId, string? note)
    {
        var noteBytes = NativeCall.ToUtf8Bytes(note);
        fixed (byte* ptr = noteBytes)
        {
            var noteText = NativeText.FromBytes(ptr, noteBytes.Length);
            var code = NativeMethods.ChangeSetRescan(
                changes: _handle,
                kindId,
                facts: _batch,
                noteText,
                out var error);
            NativeCall.ThrowIfError(code, in error);
        }
    }
}
#pragma warning restore CR1001
