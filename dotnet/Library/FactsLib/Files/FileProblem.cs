using FactsLib.Native;

namespace FactsLib;

/// <summary>A file of a current fact that is not on disk as it was recorded.</summary>
public sealed class FileProblem
{
    internal FileProblem(FactFile file, FileProblemKind problem, JobReference? job)
    {
        File = file;
        Problem = problem;
        Job = job;
    }

    /// <summary>What was recorded.</summary>
    public FactFile File { get; }

    /// <summary>The path on disk, or empty if the partition was opened without a path for the input folder.</summary>
    public string FullPath => File.FullPath;

    /// <summary>What is wrong with the file.</summary>
    public FileProblemKind Problem { get; }

    /// <summary>The job that wrote the file, or null for an input file or one of a manual entry.</summary>
    public JobReference? Job { get; }

    /// <inheritdoc />
    public override string ToString() => $"{Problem}: {File.Path}";
}

/// <summary>What is wrong with a file.</summary>
public enum FileProblemKind
{
    /// <summary>The file does not exist.</summary>
    Missing = 1,

    /// <summary>The file has another content.</summary>
    Changed = 2,

    /// <summary>The file could not be read, for example because the user has no permission.</summary>
    CannotRead = 3,
}

/// <summary>A page of changed files.</summary>
internal sealed class ChangedFilePage(NativePage<ChangedFilePageHandle> page, SchemaModel schema)
{
    private static readonly PageFunctions<ChangedFilePageHandle> Functions = new(
        NativeMethods.QueryNextChangedFiles,
        NativeMethods.ChangedFilePageCount,
        NativeMethods.ChangedFilePageFacts);

    private readonly RowSets _rowSets = new(page.Facts, schema);

    /// <param name="request">Reads the page.</param>
    /// <param name="schema">What its facts belong to.</param>
    /// <param name="progress">Is told how many files were checked.</param>
    internal static ResultPage<FileProblem>? Read(
        PageRequest request,
        SchemaModel schema,
        IProgress<FileCheckProgress>? progress)
    {
        var page = request.Read(Functions);
        // A page without changed files only tells the progress, and the query keeps each page that this returns.
        while (progress is null && page is { Count: 0 })
        {
            page.Get()
                .Dispose();
            page = request.Read(Functions);
        }
        if (page is null)
        {
            return null;
        }
        var files = new ChangedFilePage(page, schema);
        Action? onFirstUse = progress is null ? null : () => files.Report(progress);
        return new ResultPage<FileProblem>(page.Count, files.Read, OnFirstUse: onFirstUse);
    }

    private void Report(IProgress<FileCheckProgress> progress)
    {
        var code = NativeMethods.ChangedFilePageProgress(page.Get(), out var checkedFiles);
        NativeCall.ThrowIfErrorCode(code);
        progress.Report(new FileCheckProgress(in checkedFiles));
    }

    private FileProblem Read(uint index)
    {
        var code = NativeMethods.GetChangedFile(page.Get(), index, out var changed);
        NativeCall.ThrowIfErrorCode(code);
        var fileData = NativeFileData.From(in changed.File);
        var file = FactFile.FromNative(in fileData, schema);
        GC.KeepAlive(page);

        JobReference? job = changed.HasJob ? _rowSets.GetJob(in changed.Job) : null;
        return new FileProblem(file, (FileProblemKind) changed.Problem, job);
    }
}
