using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// Writes a file for the facts of a job or change set. Disposing it before <see cref="Complete" /> deletes the file.
/// </summary>
public sealed class FactFileWriter : IAsyncDisposable
{
    private readonly FileWriterHandle _handle;
    private readonly RunningCalls _calls;
    private readonly SchemaModel _schema;
    private readonly Action _throwIfOwnerClosed;
    /// <summary>Lets only one thread at a time use the handle.</summary>
    private readonly Lock _gate = new();
    private readonly WriterStream _stream;
    private FactFile? _completed;
    /// <summary>How many calls of <see cref="Complete" /> did not end yet.</summary>
    private int _completing;
    private bool _disposed;

    /// <param name="handle">The file in the engine, which this frees.</param>
    /// <param name="calls">Where completing the file counts as a call.</param>
    /// <param name="schema">The declarations of the engine.</param>
    /// <param name="throwIfOwnerClosed">Throws if no fact can have the file any more.</param>
    internal FactFileWriter(FileWriterHandle handle, RunningCalls calls, SchemaModel schema, Action throwIfOwnerClosed)
    {
        _handle = handle;
        _calls = calls;
        _schema = schema;
        _throwIfOwnerClosed = throwIfOwnerClosed;
        _stream = new WriterStream(this);
    }

    /// <summary>
    /// Takes the content of the file. It can only be written, from start to end. It can be disposed before
    /// <see cref="Complete" />, for example by a <see cref="StreamWriter" /> that writes to it.
    /// </summary>
    public Stream Stream => _stream;

    /// <summary>
    /// Closes <see cref="Stream" />, forces the file to disk, and returns it for the facts of the same job or change
    /// set. Calling this again returns the same right away.
    /// </summary>
    /// <exception cref="InvalidOperationException">A write to <see cref="Stream" /> was not awaited.</exception>
    /// <exception cref="EngineFileException">The file could not be written, and was deleted.</exception>
    public async ValueTask<FactFile> Complete(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        if (Volatile.Read(ref _completed) is { } completed)
        {
            return completed;
        }
        if (_stream.IsWriting)
        {
            // It could be lost otherwise, since writes on other threads can come after this.
            throw new InvalidOperationException("A write to the stream of the file was not awaited.");
        }
        Interlocked.Increment(ref _completing);
        try
        {
            return await _calls.Run(nameof(Complete), CompleteSync, ct)
                .ConfigureAwait(false);
        }
        finally
        {
            Interlocked.Decrement(ref _completing);
        }
    }

    private FactFile CompleteSync()
    {
        lock (_gate)
        {
            if (_completed is { } completed)
            {
                return completed;
            }
            ThrowIfClosed();
            _stream.Close();
            _completed = _handle.Complete(_schema);
            return _completed;
        }
    }

    private void Write(ReadOnlySpan<byte> bytes)
    {
        lock (_gate)
        {
            ThrowIfClosed();
            _stream.ThrowIfClosed();
            _handle.Write(bytes);
        }
    }

    private void ThrowIfClosed()
    {
        if (_disposed)
        {
            throw new ObjectDisposedException(objectName: null, "The file writer was disposed.");
        }
        _throwIfOwnerClosed();
    }

    /// <summary>Deletes the file, unless it is complete.</summary>
    public async ValueTask DisposeAsync()
    {
        await Task.Run(Close)
            .ConfigureAwait(false);
    }

    /// <summary>Works like <see cref="DisposeAsync" />, and returns whether the file was being completed.</summary>
    internal bool Close()
    {
        var completing = Volatile.Read(ref _completing);
        // Waits for a write that was not awaited.
        lock (_gate)
        {
            _disposed = true;
            _handle.Dispose();
        }
        return completing > 0;
    }

    private sealed class WriterStream(FactFileWriter writer) : Stream
    {
        private volatile bool _closed;
        private int _asyncWrites;

        /// <summary>Whether an asynchronous write did not end yet.</summary>
        internal bool IsWriting
        {
            get
            {
                var writes = Volatile.Read(ref _asyncWrites);
                return writes > 0;
            }
        }

        public override bool CanRead => false;

        public override bool CanSeek => false;

        public override bool CanWrite => !_closed;

        public override long Length => throw NotSupported();

        public override long Position
        {
            get => throw NotSupported();
            set => throw NotSupported();
        }

        internal void ThrowIfClosed()
        {
            if (_closed)
            {
                throw new ObjectDisposedException(objectName: null, "The stream of the file was closed.");
            }
        }

        public override void Write(ReadOnlySpan<byte> buffer) => writer.Write(buffer);

        public override void Write(byte[] buffer, int offset, int count)
        {
            ValidateBufferArguments(buffer, offset: offset, count: count);
            writer.Write(buffer.AsSpan(start: offset, length: count));
        }

        public override void WriteByte(byte value) => writer.Write(new ReadOnlySpan<byte>(in value));

        public override async ValueTask WriteAsync(
            ReadOnlyMemory<byte> buffer,
            CancellationToken cancellationToken = default)
        {
            Interlocked.Increment(ref _asyncWrites);
            try
            {
                await Task.Run(() => writer.Write(buffer.Span), cancellationToken)
                    .ConfigureAwait(false);
            }
            finally
            {
                Interlocked.Decrement(ref _asyncWrites);
            }
        }

        public override Task WriteAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
        {
            ValidateBufferArguments(buffer, offset: offset, count: count);
            var bytes = new ReadOnlyMemory<byte>(buffer, start: offset, length: count);
            return WriteAsync(bytes, cancellationToken)
                .AsTask();
        }

        /// <summary>Does nothing, since only <see cref="Complete" /> makes the content count.</summary>
        public override void Flush()
        {
        }

        public override Task FlushAsync(CancellationToken cancellationToken) => Task.CompletedTask;

        public override int Read(byte[] buffer, int offset, int count) => throw NotSupported();

        public override long Seek(long offset, SeekOrigin origin) => throw NotSupported();

        public override void SetLength(long value) => throw NotSupported();

        protected override void Dispose(bool disposing)
        {
            _closed = true;
            base.Dispose(disposing);
        }

        private static NotSupportedException NotSupported() =>
            new("The stream of a new file can only be written, from start to end.");
    }
}
