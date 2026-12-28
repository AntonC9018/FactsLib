using System.Diagnostics.CodeAnalysis;
using FactsLib.Native;

namespace FactsLib;

/// <summary>One property of one row in native memory, which is not freed before the cell is disposed.</summary>
internal readonly ref struct PropertyCell : IDisposable
{
    private readonly DataPage _page;
    private readonly nint _data;
    private readonly NativeRow _row;
    private readonly NativePropertyId _property;
    private readonly bool _isFilePath;

    internal PropertyCell(DataPage page, uint row, NativePropertyId property, bool isFilePath)
    {
        page.CheckReadable(property);
        _page = page;
        _data = page.GetData();
        _row = new NativeRow(RowSet: page.RowSet, Row: row);
        _property = property;
        _isFilePath = isFilePath;
    }

    internal SchemaModel Schema => _page.KindSchema.OwnerSchema;

    public void Dispose() => GC.KeepAlive(_page);

    internal bool TryGetInteger(out long value)
    {
        var code = NativeMethods.GetInteger(
            _data,
            _row,
            _property,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present;
    }

    internal bool TryGetTimestamp(out NativeTimestamp value)
    {
        var code = NativeMethods.GetTimestamp(
            _data,
            _row,
            _property,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present;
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
            _row,
            _property,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present;
    }

    internal bool TryGetHash(out NativeHash value)
    {
        var code = NativeMethods.GetHash(
            _data,
            _row,
            _property,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present;
    }

    internal bool TryGetFingerprint(out NativeText value)
    {
        var code = NativeMethods.GetFingerprint(
            _data,
            _row,
            _property,
            value: out value,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        return present;
    }

    internal bool TryGetFile(out NativeFileData value)
    {
        var code = NativeMethods.GetFile(
            _data,
            _row,
            _property,
            value: out var file,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        value = NativeFileData.From(in file);
        return present;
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
        var message = $"Required property {_property.Number} is missing in row {_row.Row}.";
        throw new EngineBugException(message);
    }
}

internal readonly record struct NativeFileData(
    NativeText Folder,
    NativeText Path,
    NativeText FullPath,
    NativeFile File)
{
    internal static NativeFileData From(in NativeFileValue value) =>
        new(Folder: value.Folder, Path: value.Path, FullPath: value.FullPath, File: value.File);

    /// <summary>Like the equality of <see cref="FactFile" />, this leaves out who wrote the file.</summary>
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

    /// <summary>The input folder, or <c>null</c> for a file written by a job or a change set.</summary>
    internal InputFolder? GetInputFolder(SchemaModel schema)
    {
        if (Folder.Length == 0)
        {
            return null;
        }
        return schema.GetInputFolder(Folder.ToString());
    }
}
