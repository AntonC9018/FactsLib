using FactsLib.Native;

namespace FactsLib;

public sealed partial class Partition
{
    /// <summary>
    /// Finds the files of current facts that are not on disk as they were recorded, input files included. A file whose
    /// size and time are as recorded counts as unchanged without reading it, unless the options say otherwise.
    /// </summary>
    /// <remarks>
    /// This changes no facts. If a file has another time but the same content, its new time is saved, so that
    /// the next query need not read it again.
    /// </remarks>
    public QueryResult<FileProblem> QueryChangedFiles(ChangedFilesOptions options, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(options);
        var nativeOptions = new NativeChangedFilesOptions
        {
            Hashing = (FactsFileHashing) options.Hashing,
            CountFiles = new NativeBool(options.Progress is not null),
        };
        return new QueryResult<FileProblem>(
            nameof(QueryChangedFiles),
            this,
            Open,
            request => ChangedFilePage.Read(request, _engine.Schema, options.Progress),
            ct);

        FactsErrorCode Open(PartitionHandle partition, out nint query, out NativeError error) =>
            NativeMethods.QueryChangedFiles(partition, in nativeOptions, out query, out error);
    }

    /// <summary>
    /// Finds the current facts that have the file at <paramref name="fullPath" />, a path on disk. The facts can be of
    /// different kinds, so each is a copy as an object of its class. A fact of a kind without a class is
    /// an <see cref="Accessor" />.
    /// </summary>
    /// <remarks>
    /// The file can be in an input folder of this partition, or one that a job or change set wrote. It does not have to
    /// exist. In an output folder, it is found by its name, even if the user edited it.
    /// </remarks>
    public QueryResult<object> QueryFactsByFile(string fullPath, CancellationToken ct)
    {
        ArgumentException.ThrowIfNullOrEmpty(fullPath);
        // The working folder can change before the query is read.
        var path = NativeCall.ToUtf8Bytes(Path.GetFullPath(fullPath));
        return new QueryResult<object>(nameof(QueryFactsByFile), this, Open, Read, ct);

        unsafe FactsErrorCode Open(PartitionHandle partition, out nint query, out NativeError error)
        {
            fixed (byte* ptr = path)
            {
                var text = NativeText.FromBytes(ptr, path.Length);
                return NativeMethods.QueryFactsByFile(partition, text, out query, out error);
            }
        }

        ResultPage<object>? Read(PageRequest request)
        {
            if (request.Read<FactsHandle>(NativeMethods.QueryNextFacts) is not { } facts)
            {
                return null;
            }
            var data = NativeData.From(facts, request.Owner);
            var page = new MixedFactsPage(data, _engine.Schema);
            return new ResultPage<object>(page.Count, index => ReadFact(page.Get(index)));
        }

        static object ReadFact(RowLocation row) => row.Kind.ReadObject(row);
    }
}
