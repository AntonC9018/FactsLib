using FactsLib.Native;

namespace FactsLib;

/// <summary>Passes the names of files to the engine.</summary>
internal static unsafe class FileCalls
{
    internal delegate FactsErrorCode Create(NativeText name, out FileWriterHandle writer, out NativeError error);

#pragma warning disable CR1000 // The engine decides the parameters.
    internal delegate FactsErrorCode Copy(
        in NativeFileValue source,
        NativeText name,
        out FileWriterHandle writer,
        out NativeError error);
#pragma warning restore CR1000

    internal static FileWriterHandle CreateFile(string name, Create create)
    {
        var bytes = NativeCall.ToUtf8Bytes(name);
        fixed (byte* ptr = bytes)
        {
            var code = create(NativeText.FromBytes(ptr, bytes.Length), out var writer, out var error);
            NativeCall.ThrowIfError(code, in error);
            return writer;
        }
    }

    /// <summary>Copies a file, and leaves it to the caller to throw if that failed.</summary>
    internal static FactsErrorCode CopyFile(
        FactFile source,
        string name,
        Copy copy,
        out FileWriterHandle writer,
        out NativeError error)
    {
        var folderBytes = NativeCall.ToUtf8Bytes(source.Folder?.Name);
        var pathBytes = NativeCall.ToUtf8Bytes(source.Path);
        var fullPathBytes = NativeCall.ToUtf8Bytes(source.FullPath);
        var nameBytes = NativeCall.ToUtf8Bytes(name);
        fixed (byte* folder = folderBytes, path = pathBytes, fullPath = fullPathBytes, newName = nameBytes)
        {
            var value = new NativeFileValue
            {
                Folder = NativeText.FromBytes(folder, folderBytes.Length),
                Path = NativeText.FromBytes(path, pathBytes.Length),
                FullPath = NativeText.FromBytes(fullPath, fullPathBytes.Length),
                File = source.ToNative(),
            };
            return copy(in value, NativeText.FromBytes(newName, nameBytes.Length), out writer, out error);
        }
    }
}
