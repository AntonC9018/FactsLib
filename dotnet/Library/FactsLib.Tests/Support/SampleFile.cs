namespace FactsLib.Tests;

internal static class SampleFile
{
    /// <summary>A folder for tests that do not read files. They have to declare one with this name.</summary>
    internal static InputFolder Folder { get; } = new("samples", index: 0);

    /// <summary>An input file that does not have to be on disk, since recording a fact does not read its files.</summary>
#pragma warning disable CR1000 // These are the properties of the file.
    internal static FactFile New(
        InputFolder folder,
        string path,
        long size,
        DateTimeOffset modifiedAt,
        Hash<byte[]> hash)
#pragma warning restore CR1000
    {
        return new FactFile(folder, path: path, size, modifiedAt, hash, origin: default, fullPath: string.Empty);
    }
}
