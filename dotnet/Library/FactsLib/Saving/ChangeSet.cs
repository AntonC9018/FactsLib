using System.Runtime.CompilerServices;
using FactsLib.Native;

namespace FactsLib;

/// <summary>What the changes of a <see cref="ChangeSet" /> did.</summary>
/// <param name="Added">Input facts that were not current before.</param>
/// <param name="Changed">Input facts that got a new version.</param>
/// <param name="Retracted">Input facts that are no longer current.</param>
/// <param name="Unchanged">
/// Changes that did nothing, such as recording what was current already, or withdrawing a manual entry that does not
/// exist.
/// </param>
/// <param name="ManualEntries">Manual entries that were added or replaced.</param>
/// <param name="WithdrawnEntries">Manual entries that were withdrawn.</param>
/// <param name="RerunRequests">Jobs that will run again.</param>
public readonly record struct ChangeCounts(
    int Added,
    int Changed,
    int Retracted,
    int Unchanged,
    int ManualEntries,
    int WithdrawnEntries,
    int RerunRequests);

// Collects changes; Save writes them in one transaction.
// Each overload takes the same thing in a different form, so CR1001 does not apply.
#pragma warning disable CR1001
/// <summary>Collects changes and saves them in one transaction.</summary>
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
    /// <summary>The last save or copy, as the partition and the engine count it.</summary>
    private RunningCall? _awaitedCall;
    /// <summary>Stops the save or copy while it is in the engine.</summary>
    private NativeCancelScope? _stopInEngine;
    private volatile bool _disposed;
    /// <summary>Disposed with this, since each keeps the folder of the files.</summary>
    private readonly List<FactFileWriter> _writers = [];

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
        Change(NativeMethods.ChangeSetRecord, fact, note, static (batch, item) => batch.AddObject(item));
    }

    /// <summary>Records a fact with optional extra properties.</summary>
    public void Record<TFact>(Fact<TFact> fact, string? note = null) where TFact : notnull
    {
        Change(NativeMethods.ChangeSetRecord, fact, note, static (batch, item) => batch.AddFact(item));
    }

    /// <summary>Records an untyped fact.</summary>
    public void Record(Fact fact, string? note = null)
    {
        Change(NativeMethods.ChangeSetRecord, fact, note, static (batch, item) => batch.AddFact(item));
    }

    /// <summary>Records multiple facts.</summary>
    public void RecordRange<TFact>(IEnumerable<TFact> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        Change(NativeMethods.ChangeSetRecord, facts, note, static (batch, items) => batch.AddObjects(items));
    }

    /// <summary>Records multiple facts with optional extra properties.</summary>
    public void RecordRange<TFact>(IEnumerable<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        Change(NativeMethods.ChangeSetRecord, facts, note, static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>Records multiple untyped facts.</summary>
    public void RecordRange(IEnumerable<Fact> facts, string? note = null)
    {
        ArgumentNullException.ThrowIfNull(facts);
        Change(NativeMethods.ChangeSetRecord, facts, note, static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>Records multiple facts from a span.</summary>
    public void RecordRange<TFact>(ReadOnlySpan<TFact> facts, string? note = null) where TFact : notnull
    {
        Change(NativeMethods.ChangeSetRecord, facts, note, static (batch, items) => batch.AddObjects(items));
    }

    /// <summary>Records multiple facts with optional extra properties from a span.</summary>
    public void RecordRange<TFact>(ReadOnlySpan<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        Change(NativeMethods.ChangeSetRecord, facts, note, static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>Records multiple untyped facts from a span.</summary>
    public void RecordRange(ReadOnlySpan<Fact> facts, string? note = null)
    {
        Change(NativeMethods.ChangeSetRecord, facts, note, static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" />.</summary>
    public void Rescan<TFact>(IEnumerable<TFact> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        ReplaceAll(
            facts,
            note,
            static changes => changes._schema.RequireKindByType(typeof(TFact)),
            static (batch, items) => batch.AddObjects(items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" />.</summary>
    public void Rescan<TFact>(IEnumerable<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        ReplaceAll(
            facts,
            note,
            static changes => changes._schema.RequireKindByType(typeof(TFact)),
            static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>Replaces all current input facts of <paramref name="kind" />.</summary>
    public void Rescan(FactKind kind, IEnumerable<Fact> facts, string? note = null)
    {
        ArgumentNullException.ThrowIfNull(facts);
        ReplaceAll(
            facts,
            note,
            changes => changes._schema.RequireOwned(kind),
            static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" /> from a span.</summary>
    public void Rescan<TFact>(ReadOnlySpan<TFact> facts, string? note = null) where TFact : notnull
    {
        ReplaceAll(
            facts,
            note,
            static changes => changes._schema.RequireKindByType(typeof(TFact)),
            static (batch, items) => batch.AddObjects(items));
    }

    /// <summary>Replaces all current input facts of kind <typeparamref name="TFact" /> from a span.</summary>
    public void Rescan<TFact>(ReadOnlySpan<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        ReplaceAll(
            facts,
            note,
            static changes => changes._schema.RequireKindByType(typeof(TFact)),
            static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>Replaces all current input facts of <paramref name="kind" /> from a span.</summary>
    public void Rescan(FactKind kind, ReadOnlySpan<Fact> facts, string? note = null)
    {
        ReplaceAll(
            facts,
            note,
            changes => changes._schema.RequireOwned(kind),
            static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>Retracts the fact identified by <paramref name="key" />.</summary>
    /// <remarks>
    /// If jobs output the fact, this is a manual entry which says that there is no such fact. It counts until
    /// <see cref="WithdrawManualEntry" />.
    /// </remarks>
    public void Retract<TKey>(TKey key, string? note = null) where TKey : IFactKey
    {
        Change(NativeMethods.ChangeSetRetract, key, note, static (batch, item) => batch.AddKey(item));
    }

    /// <summary>Retracts the facts identified by <paramref name="keys" />.</summary>
    /// <inheritdoc cref="Retract" path="/remarks" />
    public void RetractRange<TKey>(IEnumerable<TKey> keys, string? note = null) where TKey : IFactKey
    {
        ArgumentNullException.ThrowIfNull(keys);
        Change(NativeMethods.ChangeSetRetract, keys, note, static (batch, items) => batch.AddKeys(items));
    }

    /// <summary>Retracts the facts identified by <paramref name="keys" />.</summary>
    /// <inheritdoc cref="Retract" path="/remarks" />
    public void RetractRange<TKey>(ReadOnlySpan<TKey> keys, string? note = null) where TKey : IFactKey
    {
        Change(NativeMethods.ChangeSetRetract, keys, note, static (batch, items) => batch.AddKeys(items));
    }

    /// <summary>Enters a derived fact by hand.</summary>
    /// <remarks>
    /// It counts instead of what jobs output for that fact, until <see cref="WithdrawManualEntry" />. Entering the fact
    /// again replaces the entry. Its files must come from <see cref="CreateFile" /> or <see cref="CopyFile" />.
    /// </remarks>
    public void AddManualEntry<TFact>(TFact fact, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(fact);
        Change(NativeMethods.ChangeSetAddManualEntries, fact, note, static (batch, item) => batch.AddObject(item));
    }

    /// <summary>Enters a derived fact by hand, with optional extra properties.</summary>
    public void AddManualEntry<TFact>(Fact<TFact> fact, string? note = null) where TFact : notnull
    {
        Change(NativeMethods.ChangeSetAddManualEntries, fact, note, static (batch, item) => batch.AddFact(item));
    }

    /// <summary>Enters an untyped derived fact by hand.</summary>
    public void AddManualEntry(Fact fact, string? note = null)
    {
        Change(NativeMethods.ChangeSetAddManualEntries, fact, note, static (batch, item) => batch.AddFact(item));
    }

    /// <summary>Enters several derived facts by hand.</summary>
    public void AddManualEntryRange<TFact>(IEnumerable<TFact> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        Change(NativeMethods.ChangeSetAddManualEntries, facts, note, static (batch, items) => batch.AddObjects(items));
    }

    /// <summary>Enters several derived facts by hand, with optional extra properties.</summary>
    public void AddManualEntryRange<TFact>(IEnumerable<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        Change(NativeMethods.ChangeSetAddManualEntries, facts, note, static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>Enters several untyped derived facts by hand.</summary>
    public void AddManualEntryRange(IEnumerable<Fact> facts, string? note = null)
    {
        ArgumentNullException.ThrowIfNull(facts);
        Change(NativeMethods.ChangeSetAddManualEntries, facts, note, static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>Enters several derived facts by hand from a span.</summary>
    public void AddManualEntryRange<TFact>(ReadOnlySpan<TFact> facts, string? note = null) where TFact : notnull
    {
        Change(NativeMethods.ChangeSetAddManualEntries, facts, note, static (batch, items) => batch.AddObjects(items));
    }

    /// <summary>Enters several derived facts by hand, with optional extra properties from a span.</summary>
    public void AddManualEntryRange<TFact>(ReadOnlySpan<Fact<TFact>> facts, string? note = null) where TFact : notnull
    {
        Change(NativeMethods.ChangeSetAddManualEntries, facts, note, static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>Enters several untyped derived facts by hand from a span.</summary>
    public void AddManualEntryRange(ReadOnlySpan<Fact> facts, string? note = null)
    {
        Change(NativeMethods.ChangeSetAddManualEntries, facts, note, static (batch, items) => batch.AddFacts(items));
    }

    /// <summary>
    /// Withdraws the manual entry of the fact identified by <paramref name="key" />, also if it is a retraction. What
    /// the jobs output counts again. Does nothing if there is no entry.
    /// </summary>
    public void WithdrawManualEntry<TKey>(TKey key) where TKey : IFactKey
    {
        Change(Withdraw, key, note: null, static (batch, item) => batch.AddKey(item));
    }

    /// <summary>Withdraws the manual entries of the facts identified by <paramref name="keys" />.</summary>
    public void WithdrawManualEntryRange<TKey>(IEnumerable<TKey> keys) where TKey : IFactKey
    {
        ArgumentNullException.ThrowIfNull(keys);
        Change(Withdraw, keys, note: null, static (batch, items) => batch.AddKeys(items));
    }

    /// <summary>Withdraws the manual entries of the facts identified by <paramref name="keys" />.</summary>
    public void WithdrawManualEntryRange<TKey>(ReadOnlySpan<TKey> keys) where TKey : IFactKey
    {
        Change(Withdraw, keys, note: null, static (batch, items) => batch.AddKeys(items));
    }

    /// <summary>Makes the job of a rule without an anchor run again, although nothing that it reads changed.</summary>
    /// <remarks>
    /// <see cref="Save" /> throws a <see cref="JobNotFoundException" /> and saves nothing if a job does not exist
    /// after the other changes. The job is stale until an attempt that started after the save is accepted.
    /// </remarks>
    public void RequestRerun(IRule rule, string? note = null)
    {
        var request = NewRerunRequest(rule, hasKeys: false);
        Change(request, rule, note, static (_, _) => { });
    }

    /// <summary>Makes the job of the anchor fact <paramref name="key" /> run again.</summary>
    /// <inheritdoc cref="RequestRerun(IRule, string?)" path="/remarks" />
    public void RequestRerun<TKey>(IRule rule, TKey key, string? note = null) where TKey : IFactKey
    {
        var request = NewRerunRequest(rule, hasKeys: true);
        Change(request, key, note, static (batch, item) => batch.AddKey(item));
    }

    /// <summary>Makes the jobs of the anchor facts <paramref name="keys" /> run again.</summary>
    /// <inheritdoc cref="RequestRerun(IRule, string?)" path="/remarks" />
    public void RequestRerunRange<TKey>(IRule rule, IEnumerable<TKey> keys, string? note = null)
        where TKey : IFactKey
    {
        ArgumentNullException.ThrowIfNull(keys);
        var request = NewRerunRequest(rule, hasKeys: true);
        Change(request, keys, note, static (batch, items) => batch.AddKeys(items));
    }

    /// <summary>Makes the jobs of the anchor facts <paramref name="keys" /> run again.</summary>
    /// <inheritdoc cref="RequestRerun(IRule, string?)" path="/remarks" />
    public void RequestRerunRange<TKey>(IRule rule, ReadOnlySpan<TKey> keys, string? note = null)
        where TKey : IFactKey
    {
        var request = NewRerunRequest(rule, hasKeys: true);
        Change(request, keys, note, static (batch, items) => batch.AddKeys(items));
    }

    /// <summary>Saves all pending changes in one transaction.</summary>
    public Task<ChangeCounts> Save(CancellationToken ct) => RunInEngine(nameof(Save), SaveInEngine, ct);

    private ChangeCounts SaveInEngine(NativeCancel cancel, CancellationToken ct)
    {
        var code = NativeMethods.ChangeSetSave(_handle, cancel, out var counts, out var error);
        if (code == FactsErrorCode.JobNotFound)
        {
            var rule = _schema.GetRule(error.Data.JobNotFound.Rule);
            throw new JobNotFoundException(rule.Rule);
        }
        ThrowIfStopped(code, in error, ct);
        return new ChangeCounts(
            Added: checked((int) counts.Added),
            Changed: checked((int) counts.Changed),
            Retracted: checked((int) counts.Retracted),
            Unchanged: checked((int) counts.Unchanged),
            ManualEntries: checked((int) counts.ManualEntries),
            WithdrawnEntries: checked((int) counts.WithdrawnEntries),
            RerunRequests: checked((int) counts.RerunRequests));
    }

    /// <summary>Creates a file that manual entries of this change set can have.</summary>
    /// <param name="name">
    /// The name, which can have folders, such as <c>pages/1.png</c>. It must be allowed on every system. Several files
    /// can have the same.
    /// </param>
    /// <remarks>
    /// The file is deleted when this is disposed, unless a saved entry has it. This uses the database, so it can block
    /// for a short time.
    /// </remarks>
    /// <exception cref="ArgumentException">A system does not allow the name.</exception>
    /// <exception cref="DatabaseException">The database is busy for too long, or cannot be used.</exception>
    /// <exception cref="EngineFileException">The file could not be created.</exception>
    public FactFileWriter CreateFile(string name)
    {
        ArgumentException.ThrowIfNullOrEmpty(name);
        using var running = Begin(nameof(CreateFile));
        var handle = FileCalls.CreateFile(name, Create);
        var writer = new FactFileWriter(handle, _partition.Calls, _schema, ThrowIfDisposed);
        lock (_gate)
        {
            _writers.Add(writer);
        }
        return writer;

        FactsErrorCode Create(NativeText nameText, out FileWriterHandle created, out NativeError error) =>
            NativeMethods.ChangeSetCreateFile(_handle, nameText, out created, out error);
    }

    /// <summary>
    /// Copies the file of a fact, so that manual entries of this change set can have it. Where the file system can, the
    /// copy shares its content with the original.
    /// </summary>
    /// <param name="file">The file to copy.</param>
    /// <param name="name">The name of the copy, as for <see cref="CreateFile" />.</param>
    /// <param name="ct">Stops copying. Only on Linux can this stop in the middle of a file.</param>
    /// <inheritdoc cref="CreateFile" path="/remarks" />
    /// <exception cref="ArgumentException">A system does not allow the name.</exception>
    /// <exception cref="InputFileException">The partition was opened without a path for the input folder.</exception>
    /// <exception cref="EngineFileException">
    /// The file could not be copied, or does not have the content that was recorded.
    /// </exception>
    public Task<FactFile> CopyFile(FactFile file, string name, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(file);
        ArgumentException.ThrowIfNullOrEmpty(name);
        return RunInEngine(nameof(CopyFile), CopyInEngine, ct);

        FactFile CopyInEngine(NativeCancel cancel, CancellationToken token)
        {
            var code = FileCalls.CopyFile(file, name, Copy, out var writer, out var error);
            using (writer)
            {
                ThrowIfStopped(code, in error, token);
                return writer.Complete(_schema);
            }

            FactsErrorCode Copy(
                in NativeFileValue source,
                NativeText nameText,
                out FileWriterHandle copied,
                out NativeError copyError)
            {
                return NativeMethods.ChangeSetCopyFile(
                    _handle,
                    in source,
                    nameText,
                    cancel,
                    out copied,
                    out copyError);
            }
        }
    }

    /// <summary>Works in the engine on another thread. Disposing the change set stops it.</summary>
    private async Task<T> RunInEngine<T>(
        string name,
        Func<NativeCancel, CancellationToken, T> work,
        CancellationToken ct)
    {
        // Ends after the operation. Otherwise disposing the partition and then this could report the call twice.
        using var call = _partition.Calls.Enter(name);
        using var operation = Begin(name, call);
        ct.ThrowIfCancellationRequested();
        return await Task.Run(() => WorkInEngine(work, ct), ct)
            .ConfigureAwait(false);
    }

    private T WorkInEngine<T>(Func<NativeCancel, CancellationToken, T> work, CancellationToken ct)
    {
        using var cancel = NativeCancelScope.CreateAlways(ct);
        lock (_gate)
        {
            // Disposing the change set does not wait for a call that did not get here yet.
            ThrowIfDisposed();
            _stopInEngine = cancel;
        }
        try
        {
            return work(cancel.Handle, ct);
        }
        finally
        {
            lock (_gate)
            {
                _stopInEngine = null;
                Monitor.PulseAll(_gate);
            }
        }
    }

    /// <summary>Throws if a call failed. If neither the host nor its token stopped it, disposing did.</summary>
    private static void ThrowIfStopped(FactsErrorCode code, in NativeError error, CancellationToken ct)
    {
        if (code == FactsErrorCode.Cancelled && !ct.IsCancellationRequested)
        {
            throw NewDisposedException();
        }
        NativeCall.ThrowIfError(code, in error, ct);
    }

    /// <summary>
    /// Frees the changes, and deletes the files that were made for them and that no saved entry has. It blocks only if a
    /// save, a copy or <see cref="FactFileWriter.Complete" /> was not awaited, until that has stopped.
    /// </summary>
    /// <exception cref="InvalidOperationException">
    /// One of these was not awaited, or another method was still running. The change set is disposed anyway. The save
    /// changed nothing, unless it was already committing. Its task tells which.
    /// </exception>
    public void Dispose()
    {
        string? running;
        var isCompletingFile = false;
        lock (_gate)
        {
            var isFirst = !_disposed;
            _disposed = true;
            running = _running;
            _stopInEngine?.Cancel();
            while (_stopInEngine is not null)
            {
                Monitor.Wait(_gate);
            }
            // The call has stopped or will never start, so the partition and the engine need not report it too.
            _awaitedCall?.Dispose();
            if (!isFirst)
            {
                return;
            }
            // A recording method can run the host's code, even code that called this. So do not wait for it, and
            // let it free the handles when it ends.
            if (running is null || IsAwaited(running))
            {
                isCompletingFile = CloseWriters();
                FreeHandles();
            }
        }
        GC.SuppressFinalize(this);
        if (running is not null && IsAwaited(running))
        {
            throw RunningCalls.NotAwaited([running], owner: "change set");
        }
        if (isCompletingFile)
        {
            throw RunningCalls.NotAwaited([nameof(FactFileWriter.Complete)], owner: "change set");
        }
        if (running is not null)
        {
            var message = $"`{running}` was still running when the change set was disposed.";
            throw new InvalidOperationException(message);
        }
    }

    /// <summary>Whether a method works in the engine on another thread, where disposing can stop it.</summary>
    private static bool IsAwaited(string method) => method is nameof(Save) or nameof(CopyFile);

    private delegate void BatchWriter<TItems>(FactBatch batch, TItems items)
        where TItems : allows ref struct;

    /// <summary>Copies the batch into the changes of the engine.</summary>
#pragma warning disable CR1000 // The engine decides the parameters.
    private delegate FactsErrorCode NativeChange(nint changes, nint batch, NativeText note, out NativeError error);
#pragma warning restore CR1000

    /// <summary>A method that the host called, until it is disposed.</summary>
    private readonly struct RunningOperation(ChangeSet changes) : IDisposable
    {
        public void Dispose() => changes.End();
    }

    private void Change<TItems>(
        NativeChange change,
        TItems items,
        string? note,
        BatchWriter<TItems> write,
        [CallerMemberName] string method = "")
        where TItems : allows ref struct
    {
        using var running = Begin(method);
        NativeMethods.BatchClear(_batch);
        write(new FactBatch(_batch, _schema), items);
        Commit(change, note);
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
        write(new FactBatch(_batch, _schema), items);
        Commit(ReplaceKind, note);

        FactsErrorCode ReplaceKind(nint changes, nint batch, NativeText noteText, out NativeError error)
        {
            return NativeMethods.ChangeSetRescan(
                changes: changes,
                kind: kind.NativeId,
                facts: batch,
                noteText,
                out error);
        }
    }

    /// <summary>The note is not saved, since nothing of the entry stays.</summary>
    private static FactsErrorCode Withdraw(nint changes, nint batch, NativeText note, out NativeError error) =>
        NativeMethods.ChangeSetWithdrawManualEntries(changes: changes, keys: batch, out error);

    private NativeChange NewRerunRequest(IRule rule, bool hasKeys)
    {
        ArgumentNullException.ThrowIfNull(rule);
        _schema.EnsureRuleOwned(rule.Schema, nameof(rule));
        var id = rule.Schema.NativeId;
        return RequestReruns;

        FactsErrorCode RequestReruns(nint changes, nint batch, NativeText note, out NativeError error)
        {
            var keys = hasKeys ? batch : 0;
            return NativeMethods.ChangeSetRequestRerun(
                changes: changes,
                rule: id,
                keys: keys,
                note,
                out error);
        }
    }

    /// <summary>Takes no lock, since a writer calls this while disposing waits for it.</summary>
    private void ThrowIfDisposed()
    {
        if (_disposed)
        {
            throw NewDisposedException();
        }
        _partition.Calls.ThrowIfClosed();
    }

    private static ObjectDisposedException NewDisposedException() =>
        new(objectName: null, "The change set was disposed.");

    private RunningOperation Begin(string name, RunningCall? awaitedCall = null)
    {
        lock (_gate)
        {
            ThrowIfDisposed();
            if (_running is not null)
            {
                var message = $"Cannot call {name} while {_running} is in progress on this change set.";
                throw new InvalidOperationException(message);
            }
            _running = name;
            _awaitedCall = awaitedCall ?? _awaitedCall;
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
                CloseWriters();
                FreeHandles();
            }
        }
    }

    /// <summary>Waits until no writer uses its file. Returns whether one was completing it.</summary>
    private bool CloseWriters()
    {
        var isCompletingFile = false;
        foreach (var writer in _writers)
        {
            isCompletingFile |= writer.Close();
        }
        _writers.Clear();
        return isCompletingFile;
    }

    private void FreeHandles()
    {
        // Freeing 0 does nothing.
        NativeMethods.BatchFree(_batch);
        _batch = 0;
        NativeMethods.ChangeSetFree(_handle);
        _handle = 0;
    }

    private unsafe void Commit(NativeChange change, string? note)
    {
        // The host's code that made the facts can have disposed the change set.
        ThrowIfDisposed();
        using var utf8 = new Utf8Text(note ?? string.Empty, stackalloc byte[Utf8Text.ScratchSize]);
        fixed (byte* ptr = utf8.Bytes)
        {
            var noteText = NativeText.FromBytes(ptr, utf8.Bytes.Length);
            var code = change(changes: _handle, batch: _batch, noteText, out var error);
            NativeCall.ThrowIfError(code, in error);
        }
    }
}
#pragma warning restore CR1001
