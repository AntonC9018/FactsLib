using System.Runtime.CompilerServices;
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
    // An object, since Lock has no Wait.
    private readonly object _gate = new();
    private nint _handle;
    private nint _batch;
    // Saving needs the partition open, and it closes once nothing refers to it.
    private readonly Partition _partition;
    private readonly SchemaModel _schema;
    /// <summary>The method that the host called, until it ends. There can be only one at a time.</summary>
    private string? _running;
    /// <summary>Counts a running save on the partition and engine until it ends or is abandoned on dispose.</summary>
    private RunningCall _savePartitionCall;
    /// <summary>Stops the save while it is in the engine.</summary>
    private NativeCancelScope? _saveInEngine;
    /// <summary>True while SaveInEngine is executing, until native Save, cancel cleanup, and partition exit finish.</summary>
    private bool _savingInEngine;
    private bool _disposed;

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
        // Nothing refers to the change set any more, so nothing uses the handles.
        FreeHandles();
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
        using var operation = BeginSave(ct);
        return await Task.Run(() => SaveInEngine(ct), ct)
            .ConfigureAwait(false);
    }

    private ChangeCounts SaveInEngine(CancellationToken ct)
    {
        // Otherwise a save that waited for a thread could still finish before the handle is closed.
        _partition.Calls.ThrowIfClosed();
        var cancel = NativeCancelScope.CreateAlways(ct);
        var entered = false;
        try
        {
            lock (_gate)
            {
                // Disposing does not wait for a save that did not get here yet.
                ThrowIfDisposedLocked();
                _saveInEngine = cancel;
                _savingInEngine = true;
                entered = true;
            }
            var code = NativeMethods.ChangeSetSave(_handle, cancel.Handle, out var counts, out var error);
            if (code == FactsErrorCode.Cancelled && !ct.IsCancellationRequested)
            {
                throw NewDisposedException();
            }
            NativeCall.ThrowIfError(code, in error, ct);
            return new ChangeCounts(
                Added: checked((int) counts.Added),
                Changed: checked((int) counts.Changed),
                Retracted: checked((int) counts.Retracted),
                Unchanged: checked((int) counts.Unchanged));
        }
        finally
        {
            if (entered)
            {
                lock (_gate)
                {
                    _saveInEngine = null;
                }
            }
            cancel.Dispose();
            if (entered)
            {
                // Exit _running and _partition.Calls before waking Dispose(), so neither ChangeSet
                // nor Partition/Engine sees this Save after Dispose returns.
                EndSave();
                lock (_gate)
                {
                    if (_disposed)
                    {
                        FreeHandles();
                    }
                    _savingInEngine = false;
                    Monitor.PulseAll(_gate);
                }
            }
        }
    }

    /// <summary>Frees the changes. It blocks only if a save was not awaited, until that save has stopped.</summary>
    /// <exception cref="InvalidOperationException">
    /// A save was not awaited, or another method was still running. The change set is disposed anyway, and a
    /// stopped save changed nothing.
    /// </exception>
    public void Dispose()
    {
        string? running;
        RunningCall abandonedSave = default;
        lock (_gate)
        {
            if (_disposed)
            {
                while (_savingInEngine)
                {
                    Monitor.Wait(_gate);
                }
                return;
            }
            _disposed = true;
            running = _running;
            _saveInEngine?.Cancel();
            while (_savingInEngine)
            {
                Monitor.Wait(_gate);
            }
            if (running == nameof(Save))
            {
                abandonedSave = _savePartitionCall;
                _savePartitionCall = default;
            }
            // A recording method can run the host's code, even code that called this. So do not wait for it, and
            // let it free the handles when it ends.
            if (running is null or nameof(Save))
            {
                FreeHandles();
            }
        }
        abandonedSave.Dispose();
        GC.SuppressFinalize(this);
        if (running == nameof(Save))
        {
            throw RunningCalls.NotAwaited([running], owner: "change set");
        }
        if (running is not null)
        {
            var message = $"`{running}` was still running when the change set was disposed.";
            throw new InvalidOperationException(message);
        }
    }

    private delegate void BatchWriter<TItems>(ChangeSet changes, TItems items)
        where TItems : allows ref struct;

    private enum Operation
    {
        Record,
        Retract,
        Rescan,
    }

    /// <summary>A method that the host called, until it is disposed.</summary>
    private readonly struct RunningOperation(ChangeSet changes) : IDisposable
    {
        public void Dispose() => changes.End();
    }

    /// <summary>A save that the host started, until it ends.</summary>
    private readonly struct SaveOperation(ChangeSet changes) : IDisposable
    {
        public void Dispose() => changes.EndSave();
    }

    private void Change<TItems>(
        Operation operation,
        TItems items,
        string? note,
        BatchWriter<TItems> write,
        [CallerMemberName] string method = "")
        where TItems : allows ref struct
    {
        using var running = Begin(method);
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
        using var running = Begin(nameof(Rescan));
        var kind = requireKind(this);
        NativeMethods.BatchClear(_batch);
        write(this, items);
        Commit(Operation.Rescan, note, rescanKindId: kind.NativeId);
    }

    private void ThrowIfDisposedLocked()
    {
        if (_disposed)
        {
            throw NewDisposedException();
        }
        _partition.Calls.ThrowIfClosed();
    }

    private static ObjectDisposedException NewDisposedException() =>
        new(objectName: null, "The change set was disposed.");

    private static InvalidOperationException AlreadyRunningException(string name, string running)
    {
        var message = $"Cannot call {name} while {running} is in progress on this change set.";
        return new InvalidOperationException(message);
    }

    private SaveOperation BeginSave(CancellationToken ct)
    {
        lock (_gate)
        {
            ThrowIfDisposedLocked();
            if (_running is not null)
            {
                throw AlreadyRunningException(name: nameof(Save), running: _running);
            }
            ct.ThrowIfCancellationRequested();
        }

        var partitionCall = _partition.Calls.Enter(nameof(Save));
        Exception? error;
        lock (_gate)
        {
            if (!_disposed && _running is null)
            {
                _running = nameof(Save);
                _savePartitionCall = partitionCall;
                return new SaveOperation(this);
            }
            error = _disposed
                ? NewDisposedException()
                : AlreadyRunningException(name: nameof(Save), running: _running!);
        }
        partitionCall.Dispose();
        throw error;
    }

    private void EndSave()
    {
        RunningCall partitionCall;
        lock (_gate)
        {
            if (_running == nameof(Save))
            {
                _running = null;
            }
            partitionCall = _savePartitionCall;
            _savePartitionCall = default;
            if (_disposed && !_savingInEngine)
            {
                FreeHandles();
            }
        }
        partitionCall.Dispose();
    }

    private RunningOperation Begin(string name)
    {
        lock (_gate)
        {
            ThrowIfDisposedLocked();
            if (_running is not null)
            {
                throw AlreadyRunningException(name: name, running: _running);
            }
            _running = name;
        }
        return new RunningOperation(this);
    }

    private void End()
    {
        lock (_gate)
        {
            _running = null;
            if (_disposed)
            {
                FreeHandles();
            }
        }
    }

    private void FreeHandles()
    {
        // Freeing 0 does nothing.
        NativeMethods.BatchFree(_batch);
        _batch = 0;
        NativeMethods.ChangeSetFree(_handle);
        _handle = 0;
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
        lock (_gate)
        {
            // The host's code that made the facts can have disposed the change set.
            ThrowIfDisposedLocked();
        }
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
