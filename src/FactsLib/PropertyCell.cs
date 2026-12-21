using System.Diagnostics.CodeAnalysis;
using FactsLib.Native;

namespace FactsLib;

/// <summary>One property of one row in native memory. The user keeps the page alive.</summary>
internal readonly record struct PropertyCell(
    nint Data,
    uint Row,
    uint Property,
    SchemaModel Schema,
    bool IsFilePath = false)
{
    internal bool TryGetInteger(out long value)
    {
        var code = NativeMethods.GetInteger(
            Data,
            rowSet: 0,
            property: Property,
            row: Row,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present != 0;
    }

    internal bool TryGetTimestamp(out NativeTimestamp value)
    {
        var code = NativeMethods.GetTimestamp(
            Data,
            rowSet: 0,
            property: Property,
            row: Row,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present != 0;
    }

    /// <summary>Reads text or bytes.</summary>
    internal bool TryGetText(out NativeText value)
    {
        if (IsFilePath)
        {
            var hasFile = TryGetFile(out var file);
            value = file.Path;
            return hasFile;
        }
        var code = NativeMethods.GetText(
            Data,
            rowSet: 0,
            property: Property,
            row: Row,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        var hasText = present != 0;
        return hasText;
    }

    internal bool TryGetHash(out NativeHash value)
    {
        var code = NativeMethods.GetHash(
            Data,
            rowSet: 0,
            property: Property,
            row: Row,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present != 0;
    }

    internal bool TryGetFingerprint(out NativeText value)
    {
        var code = NativeMethods.GetFingerprint(
            Data,
            rowSet: 0,
            property: Property,
            row: Row,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present != 0;
    }

    internal bool TryGetFile(out NativeFileData value)
    {
        var code = NativeMethods.GetFile(
            Data,
            rowSet: 0,
            property: Property,
            row: Row,
            folder: out var folder,
            path: out var path,
            fullPath: out _,
            file: out var file,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        value = new NativeFileData(Folder: folder, Path: path, File: file);
        return present != 0;
    }

    internal NativeText GetText()
    {
        var present = TryGetText(out var text);
        RequirePresent(present);
        return text;
    }

    internal NativeFileData GetFile()
    {
        var present = TryGetFile(out var file);
        RequirePresent(present);
        return file;
    }

    internal void RequirePresent(bool present)
    {
        if (!present)
        {
            ThrowMissing();
        }
    }

    [DoesNotReturn]
    private void ThrowMissing()
    {
        var message = $"Required property {Property} is missing in row {Row}.";
        throw new EngineBugException(message);
    }
}

internal readonly record struct NativeFileData(NativeText Folder, NativeText Path, NativeFile File)
{
    internal bool HasSameContent(in NativeFileData other)
    {
        if (!Folder.AsSpan().SequenceEqual(other.Folder.AsSpan()))
        {
            return false;
        }
        if (!Path.AsSpan().SequenceEqual(other.Path.AsSpan()))
        {
            return false;
        }
        if (File.Size != other.File.Size || File.ModifiedAt.Ticks != other.File.ModifiedAt.Ticks)
        {
            return false;
        }
        var sameHash = ContentHash == other.ContentHash;
        return sameHash;
    }

    internal void AddTo(ref HashCode hash)
    {
        hash.AddBytes(Folder.AsSpan());
        hash.AddBytes(Path.AsSpan());
        hash.Add(File.Size);
        hash.Add(File.ModifiedAt.Ticks);
        hash.Add(ContentHash);
    }

    internal Hash<byte[]> ContentHash
    {
        get
        {
            var file = File;
            return new Hash<byte[]>(in file.Hash);
        }
    }

    /// <summary>The input folder, or <c>null</c> for a file written by a job.</summary>
    internal InputFolder? GetInputFolder(SchemaModel schema)
    {
        if (Folder.Length == 0)
        {
            return null;
        }
        return schema.GetInputFolder(Folder.ToString());
    }
}
