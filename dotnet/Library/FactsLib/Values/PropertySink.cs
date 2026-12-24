using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// Takes one property value: sets it in the current row of a batch, adds an equality to a filter, or a condition to a lookup.
/// </summary>
internal readonly unsafe struct PropertySink
{
    private readonly nint _handle;
    private readonly NativePropertyId _property;
    private readonly Target _target;
    /// <summary>What is compared with the value, if it is for a lookup.</summary>
    private readonly NativeCondition _condition;

    private PropertySink(nint handle, NativePropertyId property, Target target, NativeCondition condition = default)
    {
        _handle = handle;
        _property = property;
        _target = target;
        _condition = condition;
    }

    private enum Target
    {
        Batch,
        Filter,
        Lookup,
    }

    internal static PropertySink ForBatch(nint batch, NativePropertyId property) =>
        new(batch, property, Target.Batch);

    internal static PropertySink ForFilter(nint filter, NativePropertyId property) =>
        new(filter, property, Target.Filter);

    internal static PropertySink ForLookup(nint schema, NativeCondition condition) =>
        new(schema, condition.Property, Target.Lookup, condition);

    internal void SetInteger(long value)
    {
        NativeError error;
        var code = _target switch
        {
            Target.Batch => NativeMethods.BatchSetInteger(_handle, _property, value, out error),
            Target.Filter => NativeMethods.FilterInteger(_handle, _property, value, out error),
            _ => NativeMethods.InputWhereInteger(_handle, in _condition, value, out error),
        };
        NativeCall.ThrowIfError(code, in error);
    }

    internal void SetTimestamp(NativeTimestamp value)
    {
        NativeError error;
        var code = _target switch
        {
            Target.Batch => NativeMethods.BatchSetTimestamp(_handle, _property, value, out error),
            Target.Filter => NativeMethods.FilterTimestamp(_handle, _property, value, out error),
            _ => NativeMethods.InputWhereTimestamp(_handle, in _condition, value, out error),
        };
        NativeCall.ThrowIfError(code, in error);
    }

    /// <summary>Sets text or bytes.</summary>
    internal void SetText(ReadOnlySpan<byte> value)
    {
        fixed (byte* ptr = value)
        {
            var text = NativeText.FromBytes(ptr, value.Length);
            NativeError error;
            var code = _target switch
            {
                Target.Batch => NativeMethods.BatchSetText(_handle, _property, text, out error),
                Target.Filter => NativeMethods.FilterText(_handle, _property, text, out error),
                _ => NativeMethods.InputWhereText(_handle, in _condition, text, out error),
            };
            NativeCall.ThrowIfError(code, in error);
        }
    }

    internal void SetHash(in NativeHash value)
    {
        NativeError error;
        var code = _target switch
        {
            Target.Batch => NativeMethods.BatchSetHash(_handle, _property, in value, out error),
            Target.Filter => NativeMethods.FilterHash(_handle, _property, in value, out error),
            _ => NativeMethods.InputWhereHash(_handle, in _condition, in value, out error),
        };
        NativeCall.ThrowIfError(code, in error);
    }

    internal void SetFingerprint(ReadOnlySpan<byte> value)
    {
        fixed (byte* ptr = value)
        {
            var text = NativeText.FromBytes(ptr, value.Length);
            NativeError error;
            var code = _target switch
            {
                Target.Batch => NativeMethods.BatchSetFingerprint(_handle, _property, text, out error),
                Target.Filter => NativeMethods.FilterFingerprint(_handle, _property, text, out error),
                _ => NativeMethods.InputWhereFingerprint(_handle, in _condition, text, out error),
            };
            NativeCall.ThrowIfError(code, in error);
        }
    }

    internal void SetFile(FileContent value)
    {
        using var folder = new Utf8Text(
            value.Folder?.Name ?? string.Empty,
            stackalloc byte[Utf8Text.ScratchSize]);
        using var path = new Utf8Text(
            value.Path,
            stackalloc byte[Utf8Text.ScratchSize]);
        fixed (byte* folderPtr = folder.Bytes)
        {
            fixed (byte* pathPtr = path.Bytes)
            {
                var modifiedAt = PropertyCodec.ToUnixTicks(value.ModifiedAt);
                var file = new NativeFile
                {
                    Size = value.Size,
                    ModifiedAt = new NativeTimestamp(modifiedAt),
                    Hash = value.Hash.ToNative(),
                };
                var folderText = NativeText.FromBytes(folderPtr, folder.Bytes.Length);
                var pathText = NativeText.FromBytes(pathPtr, path.Bytes.Length);
                var data = new NativeFileData(Folder: folderText, Path: pathText, File: file);
                SetFile(in data);
            }
        }
    }

    internal void SetFile(in NativeFileData value)
    {
        if (_target != Target.Batch)
        {
            throw new ArgumentException("A file property can only be compared by hash.");
        }
        var file = value.File;
        var code = NativeMethods.BatchSetFile(
            _handle,
            _property,
            folder: value.Folder,
            path: value.Path,
            in file,
            out var error);
        NativeCall.ThrowIfError(code, in error);
    }
}
