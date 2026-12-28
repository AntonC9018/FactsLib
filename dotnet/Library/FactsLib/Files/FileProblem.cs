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
internal sealed class ChangedFilesPage(NativeData data, SchemaModel schema)
{
    private readonly JobReferences _jobs = new(data, schema);

    internal uint GetCount()
    {
        var code = NativeMethods.ChangedFileCount(data.Get(), out var count);
        GC.KeepAlive(data);
        NativeCall.ThrowIfErrorCode(code);
        return count;
    }

    internal FileProblem Read(uint index)
    {
        var code = NativeMethods.GetChangedFile(data.Get(), index, out var changed);
        NativeCall.ThrowIfErrorCode(code);
        var fileData = NativeFileData.From(in changed.File);
        var file = FactFile.FromNative(in fileData, schema);
        GC.KeepAlive(data);

        JobReference? job = null;
        if (changed.HasJob)
        {
            NativeRow? key = changed.HasKey ? changed.Key : null;
            job = _jobs.Get(changed.Rule, key);
        }
        return new FileProblem(file, (FileProblemKind) changed.Problem, job);
    }
}
