using System.Diagnostics.CodeAnalysis;
using FactsLib.Native;

namespace FactsLib;

/// <summary>One property of one row in native memory, which is not freed before the cell is disposed.</summary>
internal readonly ref struct PropertyCell : IDisposable
{
    private readonly DataPage _page;
    private readonly nint _data;
    private readonly uint _row;
    private readonly uint _property;
    private readonly bool _isFilePath;

    internal PropertyCell(DataPage page, uint row, uint property, bool isFilePath)
    {
        _page = page;
        _data = page.GetData();
        _row = row;
        _property = property;
        _isFilePath = isFilePath;
    }

    internal SchemaModel Schema => _page.KindSchema.OwnerSchema;

    public void Dispose() => GC.KeepAlive(_page);

    internal bool TryGetInteger(out long value)
    {
        var code = NativeMethods.GetInteger(
            _data,
            rowSet: _page.RowSet,
            property: _property,
            row: _row,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present != 0;
    }

    internal bool TryGetTimestamp(out NativeTimestamp value)
    {
        var code = NativeMethods.GetTimestamp(
            _data,
            rowSet: _page.RowSet,
            property: _property,
            row: _row,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present != 0;
    }

    /// <summary>Reads text or bytes.</summary>
    internal bool TryGetText(out NativeText value)
    {
        if (_isFilePath)
        {
            var hasFile = TryGetFile(out var file);
            value = file.Path;
            return hasFile;
        }
        var code = NativeMethods.GetText(
            _data,
            rowSet: _page.RowSet,
            property: _property,
            row: _row,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        var hasText = present != 0;
        return hasText;
    }

    internal bool TryGetHash(out NativeHash value)
    {
        var code = NativeMethods.GetHash(
            _data,
            rowSet: _page.RowSet,
            property: _property,
            row: _row,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present != 0;
    }

    internal bool TryGetFingerprint(out NativeText value)
    {
        var code = NativeMethods.GetFingerprint(
            _data,
            rowSet: _page.RowSet,
            property: _property,
            row: _row,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present != 0;
    }

    internal bool TryGetFile(out NativeFileData value)
    {
        var code = NativeMethods.GetFile(
            _data,
            rowSet: _page.RowSet,
            property: _property,
            row: _row,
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
        var message = $"Required property {_property} is missing in row {_row}.";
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
