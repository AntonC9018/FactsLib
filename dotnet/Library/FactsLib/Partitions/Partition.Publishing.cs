using FactsLib.Native;

namespace FactsLib;

public sealed partial class Partition
{
    /// <summary>
    /// Makes an output folder match the files of the current facts. It copies in files that are missing or old,
    /// deletes those of facts that are no longer current, and leaves everything else to the user.
    /// </summary>
    /// <remarks>
    /// A problem with one file is in the result, and the others are still published. It can run during a run, and
    /// publishes what was saved until then. If it is cancelled or the process dies, publishing again finishes it.
    /// </remarks>
    /// <exception cref="ArgumentException">
    /// The folder is not of this engine, or the partition was opened without a path for it.
    /// </exception>
    /// <exception cref="EngineFileException">The output folder could not be created or read.</exception>
    /// <exception cref="InvalidOperationException">
    /// The folder with the files of the engine is gone. Nothing was changed.
    /// </exception>
    public async Task<PublishResult> Publish(OutputFolder folder, PublishOptions options, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(folder);
        ArgumentNullException.ThrowIfNull(options);
        var handle = RequireHandle();
        _engine.Schema.OutputFolders.EnsureOwned(folder, nameof(folder));
        ct.ThrowIfCancellationRequested();
        var nativeOptions = new NativePublishOptions
        {
            EditedFiles = (FactsEditedFiles) options.EditedFiles,
            Hashing = (FactsFileHashing) options.Hashing,
            DryRun = new NativeBool(options.DryRun),
        };

        return await Calls.Run(nameof(Publish), PublishSync, ct)
            .ConfigureAwait(false);

        PublishResult PublishSync()
        {
            using var cancel = NativeCancelScope.Create(ct);
            var code = NativeMethods.Publish(
                handle,
                folder.NativeId,
                in nativeOptions,
                cancel.Handle,
                out var result,
                out var error);
            NativeCall.ThrowIfError(code, in error, ct);
            return new PublishResult(result, _engine);
        }
    }
}
