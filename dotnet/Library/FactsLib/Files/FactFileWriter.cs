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
    /// set. Calling this again returns the same.
    /// </summary>
    /// <exception cref="EngineFileException">The file could not be written, and was deleted.</exception>
    public async Task<FactFile> Complete(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        return await _calls.Run(nameof(Complete), CompleteSync, ct)
            .ConfigureAwait(false);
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
        await Task.Run(
                () =>
                {
                    // Waits for a write that was not awaited.
                    lock (_gate)
                    {
                        _disposed = true;
                        _handle.Dispose();
                    }
                })
            .ConfigureAwait(false);
    }

    private sealed class WriterStream(FactFileWriter writer) : Stream
    {
        private volatile bool _closed;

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

        public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancellationToken = default)
        {
            var write = Task.Run(() => writer.Write(buffer.Span), cancellationToken);
            return new ValueTask(write);
        }

        public override Task WriteAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
        {
            ValidateBufferArguments(buffer, offset: offset, count: count);
            var bytes = new ReadOnlyMemory<byte>(buffer, start: offset, length: count);
            return Task.Run(() => writer.Write(bytes.Span), cancellationToken);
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
