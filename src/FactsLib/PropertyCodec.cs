using System.Buffers;
using System.Globalization;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Text;
using FactsLib.Native;

namespace FactsLib;

internal readonly record struct PropertyDescriptor(FactsType Type, FactsKeep Keep);

internal sealed record DeclaredProperty(
    string Name,
    Type ClrType,
    PropertyDescriptor Descriptor,
    FactsPropertyFlags Flags);

internal static class PropertyCodec
{
    private const long UnixEpochTicks = 621_355_968_000_000_000L; // DateTimeOffset.UnixEpoch.Ticks

    internal static PropertyDescriptor Describe<T>() => Describe(typeof(T));

    internal static PropertyDescriptor Describe(Type type)
    {
        type = Nullable.GetUnderlyingType(type) ?? type;

        if (type == typeof(int))
        {
            return new PropertyDescriptor(FactsType.Integer, FactsKeep.Value);
        }
        if (type == typeof(long))
        {
            return new PropertyDescriptor(FactsType.Integer, FactsKeep.Value);
        }
        if (type == typeof(DateOnly))
        {
            return new PropertyDescriptor(FactsType.Integer, FactsKeep.Value);
        }
        if (type.IsEnum)
        {
            return new PropertyDescriptor(FactsType.Integer, FactsKeep.Value);
        }
        if (type == typeof(DateTimeOffset))
        {
            return new PropertyDescriptor(FactsType.Timestamp, FactsKeep.Value);
        }
        if (type == typeof(bool))
        {
            return new PropertyDescriptor(FactsType.Boolean, FactsKeep.Value);
        }
        if (type == typeof(string))
        {
            return new PropertyDescriptor(FactsType.Text, FactsKeep.Value);
        }
        if (type == typeof(byte[]) || type == typeof(Guid))
        {
            return new PropertyDescriptor(FactsType.Bytes, FactsKeep.Value);
        }
        if (type == typeof(FileContent))
        {
            return new PropertyDescriptor(FactsType.File, FactsKeep.Value);
        }
        if (type == typeof(Hash<string>))
        {
            return new PropertyDescriptor(FactsType.Text, FactsKeep.Hash);
        }
        if (type == typeof(Hash<byte[]>))
        {
            return new PropertyDescriptor(FactsType.Bytes, FactsKeep.Hash);
        }
        if (type == typeof(Fingerprint<string>))
        {
            return new PropertyDescriptor(FactsType.Text, FactsKeep.Fingerprint);
        }
        if (type == typeof(Fingerprint<byte[]>))
        {
            return new PropertyDescriptor(FactsType.Bytes, FactsKeep.Fingerprint);
        }

        var message = $"Unsupported property type '{type.FullName}'.";
        throw new ArgumentException(message);
    }

    internal static bool IsSupportedLeafType(Type type)
    {
        type = Nullable.GetUnderlyingType(type) ?? type;
        if (type == typeof(int) || type == typeof(long) || type == typeof(bool))
        {
            return true;
        }
        if (type.IsEnum || type == typeof(DateOnly) || type == typeof(DateTimeOffset))
        {
            return true;
        }
        if (type == typeof(Guid) || type == typeof(string) || type == typeof(byte[]))
        {
            return true;
        }
        if (type == typeof(FileContent))
        {
            return true;
        }
        if (type == typeof(Hash<string>) || type == typeof(Hash<byte[]>))
        {
            return true;
        }
        if (type == typeof(Fingerprint<string>) || type == typeof(Fingerprint<byte[]>))
        {
            return true;
        }
        return false;
    }

    internal static bool IsInPlaceType(Type type)
    {
        type = Nullable.GetUnderlyingType(type) ?? type;
        if (type == typeof(string) || type == typeof(byte[]) || type == typeof(FileContent))
        {
            return true;
        }
        var isLeaf = IsSupportedLeafType(type);
        if (isLeaf)
        {
            return false;
        }
        return true;
    }

    internal static long ToUnixTicks(DateTimeOffset value) => value.UtcTicks - UnixEpochTicks;

    internal static DateTimeOffset FromUnixTicks(long ticks)
    {
        const long minUnixTicks = -UnixEpochTicks;
        var maxUnixTicks = DateTimeOffset.MaxValue.Ticks - UnixEpochTicks;
        if (ticks < minUnixTicks || ticks > maxUnixTicks)
        {
            throw new DamagedDataException("Timestamp value is out of range for DateTimeOffset.");
        }
        return new DateTimeOffset(ticks + UnixEpochTicks, TimeSpan.Zero);
    }

    internal static FactValue BoxValue<T>(T value) where T : notnull => BoxValueObject(value);

    internal static FactValue BoxValueObject(object value)
    {
        switch (value)
        {
            case int i:
                return FactValue.FromInteger(i);
            case long l:
                return FactValue.FromInteger(l);
            case bool b:
                var boolInt = b ? 1 : 0;
                return FactValue.FromInteger(boolInt);
            case Enum e:
                var underlying = Enum.GetUnderlyingType(e.GetType());
                var raw = underlying == typeof(ulong)
                    ? unchecked((long) Convert.ToUInt64(e, CultureInfo.InvariantCulture))
                    : Convert.ToInt64(e, CultureInfo.InvariantCulture);
                return FactValue.FromInteger(raw);
            case DateOnly d:
                return FactValue.FromInteger(d.DayNumber);
            case DateTimeOffset dto:
                return FactValue.FromTimestamp(ToUnixTicks(dto));
            case string s:
                return FactValue.FromText(s);
            case byte[] bytes:
                return FactValue.FromBytes(bytes);
            case Guid g:
                return FactValue.FromGuid(g);
            case FileContent f:
                return FactValue.FromFile(f);
            case Hash<string> hs:
                return FactValue.FromHash(hs.ToNative());
            case Hash<byte[]> hb:
                return FactValue.FromHash(hb.ToNative());
            case Fingerprint<string> fs:
                return FactValue.FromFingerprint(fs.ToArray());
            case Fingerprint<byte[]> fb:
                return FactValue.FromFingerprint(fb.ToArray());
            default:
                var message = $"Unsupported property value type '{value.GetType().FullName}'.";
                throw new ArgumentException(message);
        }
    }

    internal static FactValue BoxAccessor<T>(Accessor<T> accessor) where T : notnull
    {
        var type = typeof(T);
        if (type == typeof(string))
        {
            var strAccessor = Unsafe.As<Accessor<T>, Accessor<string>>(ref accessor);
            var utf8 = strAccessor.GetUtf8Span().ToArray();
            strAccessor.KeepAlive();
            return FactValue.FromTextBytes(utf8);
        }
        if (type == typeof(byte[]))
        {
            var bytesAccessor = Unsafe.As<Accessor<T>, Accessor<byte[]>>(ref accessor);
            var value = FactValue.FromBytes(bytesAccessor.GetBytesSpan());
            bytesAccessor.KeepAlive();
            return value;
        }
        if (type == typeof(FileContent))
        {
            var fileAccessor = Unsafe.As<Accessor<T>, Accessor<FileContent>>(ref accessor);
            return FactValue.FromFile(fileAccessor.GetValue());
        }
        return BoxValue(accessor.GetValue());
    }

    internal static unsafe void WriteBatchValue(nint batch, uint propertyIndex, in FactValue value)
    {
        switch (value.Kind)
        {
            case FactValueKind.Missing:
                return;
            case FactValueKind.Integer:
                NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetInteger(batch, propertyIndex, value.IntValue));
                return;
            case FactValueKind.Timestamp:
                var timestamp = new NativeTimestamp(value.IntValue);
                NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetTimestamp(batch, propertyIndex, timestamp));
                return;
            case FactValueKind.Text:
            case FactValueKind.Bytes:
                fixed (byte* ptr = value.Bytes)
                {
                    var text = NativeText.FromBytes(ptr, value.Bytes.Length);
                    NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetText(batch, propertyIndex, text));
                }
                return;
            case FactValueKind.Hash:
                var hash = value.HashValue;
                var hashCode = NativeMethods.BatchSetHash(batch, propertyIndex, in hash);
                NativeCall.ThrowIfErrorCode(hashCode);
                return;
            case FactValueKind.Fingerprint:
                fixed (byte* ptr = value.Bytes)
                {
                    var fpText = NativeText.FromBytes(ptr, value.Bytes.Length);
                    NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetFingerprint(batch, propertyIndex, fpText));
                }
                return;
            case FactValueKind.File:
                var file = value.FileValue!;
                var folderBytes = NativeCall.ToUtf8Bytes(file.Folder?.Name);
                var pathBytes = NativeCall.ToUtf8Bytes(file.Path);
                var nativeFile = new NativeFile
                {
                    Size = file.Size,
                    ModifiedAt = new NativeTimestamp(ToUnixTicks(file.ModifiedAt)),
                    Hash = file.Hash.ToNative(),
                };
                fixed (byte* folderPtr = folderBytes)
                {
                    fixed (byte* pathPtr = pathBytes)
                    {
                        var folderText = NativeText.FromBytes(folderPtr, folderBytes.Length);
                        var pathText = NativeText.FromBytes(pathPtr, pathBytes.Length);
                        var code = NativeMethods.BatchSetFile(
                            batch,
                            propertyIndex,
                            folder: folderText,
                            path: pathText,
                            in nativeFile);
                        NativeCall.ThrowIfErrorCode(code);
                    }
                }
                return;
            default:
                var message = $"Unknown fact value kind: {value.Kind}.";
                throw new ArgumentException(message);
        }
    }

    internal static unsafe void WriteBatchValueDirect<T>(nint batch, uint propertyIndex, T value)
    {
        if (value is null)
        {
            return;
        }
        if (typeof(T) == typeof(int))
        {
            var intVal = Unsafe.As<T, int>(ref value);
            var intCode = NativeMethods.BatchSetInteger(batch, propertyIndex, intVal);
            NativeCall.ThrowIfErrorCode(intCode);
        }
        else if (typeof(T) == typeof(long))
        {
            var longVal = Unsafe.As<T, long>(ref value);
            NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetInteger(batch, propertyIndex, longVal));
        }
        else if (typeof(T) == typeof(bool))
        {
            var boolVal = Unsafe.As<T, bool>(ref value) ? 1 : 0;
            NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetInteger(batch, propertyIndex, boolVal));
        }
        else if (typeof(T) == typeof(DateOnly))
        {
            var days = Unsafe.As<T, DateOnly>(ref value).DayNumber;
            NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetInteger(batch, propertyIndex, days));
        }
        else if (typeof(T) == typeof(DateTimeOffset))
        {
            var ticks = ToUnixTicks(Unsafe.As<T, DateTimeOffset>(ref value));
            var ts = new NativeTimestamp(ticks);
            NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetTimestamp(batch, propertyIndex, ts));
        }
        else if (typeof(T) == typeof(Guid))
        {
            Span<byte> buf = stackalloc byte[16];
            Unsafe.As<T, Guid>(ref value).TryWriteBytes(buf);
            fixed (byte* ptr = buf)
            {
                var guidText = NativeText.FromBytes(ptr, 16);
                NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetText(batch, propertyIndex, guidText));
            }
        }
        else if (typeof(T) == typeof(string))
        {
            var str = Unsafe.As<T, string>(ref value);
            WriteBatchString(batch, propertyIndex, str.AsSpan());
        }
        else if (typeof(T) == typeof(byte[]))
        {
            var bytes = Unsafe.As<T, byte[]>(ref value);
            fixed (byte* ptr = bytes)
            {
                var bytesText = NativeText.FromBytes(ptr, bytes.Length);
                NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetText(batch, propertyIndex, bytesText));
            }
        }
        else if (typeof(T) == typeof(Hash<string>))
        {
            var hash = Unsafe.As<T, Hash<string>>(ref value).ToNative();
            var hashCode = NativeMethods.BatchSetHash(batch, propertyIndex, in hash);
            NativeCall.ThrowIfErrorCode(hashCode);
        }
        else if (typeof(T) == typeof(Hash<byte[]>))
        {
            var hash = Unsafe.As<T, Hash<byte[]>>(ref value).ToNative();
            var hashCode = NativeMethods.BatchSetHash(batch, propertyIndex, in hash);
            NativeCall.ThrowIfErrorCode(hashCode);
        }
        else if (typeof(T) == typeof(Fingerprint<string>))
        {
            var rawBytes = Unsafe.As<T, Fingerprint<string>>(ref value).ToArray();
            fixed (byte* ptr = rawBytes)
            {
                var fpText = NativeText.FromBytes(ptr, rawBytes.Length);
                NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetFingerprint(batch, propertyIndex, fpText));
            }
        }
        else if (typeof(T) == typeof(Fingerprint<byte[]>))
        {
            var rawBytes = Unsafe.As<T, Fingerprint<byte[]>>(ref value).ToArray();
            fixed (byte* ptr = rawBytes)
            {
                var fpText = NativeText.FromBytes(ptr, rawBytes.Length);
                NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetFingerprint(batch, propertyIndex, fpText));
            }
        }
        else
        {
            var boxed = BoxValueObject(value);
            WriteBatchValue(batch, propertyIndex, in boxed);
        }
    }

    internal static unsafe void WriteBatchString(nint batch, uint propertyIndex, ReadOnlySpan<char> chars)
    {
        var maxBytes = Encoding.UTF8.GetMaxByteCount(chars.Length);
        if (maxBytes <= 256)
        {
            Span<byte> buf = stackalloc byte[maxBytes];
            var len = Encoding.UTF8.GetBytes(chars, buf);
            fixed (byte* ptr = buf)
            {
                var text = NativeText.FromBytes(ptr, len);
                NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetText(batch, propertyIndex, text));
            }
            return;
        }
        var rented = ArrayPool<byte>.Shared.Rent(maxBytes);
        try
        {
            var len = Encoding.UTF8.GetBytes(chars, rented);
            fixed (byte* ptr = rented)
            {
                var text = NativeText.FromBytes(ptr, len);
                NativeCall.ThrowIfErrorCode(NativeMethods.BatchSetText(batch, propertyIndex, text));
            }
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(rented);
        }
    }

    internal static unsafe void WriteBatchAccessor<T>(nint batch, uint propertyIndex, Accessor<T> accessor)
        where T : notnull
    {
        if (typeof(T) == typeof(string))
        {
            var strAccessor = Unsafe.As<Accessor<T>, Accessor<string>>(ref accessor);
            var span = strAccessor.GetUtf8Span();
            FactsErrorCode code;
            fixed (byte* ptr = span)
            {
                var text = NativeText.FromBytes(ptr, span.Length);
                code = NativeMethods.BatchSetText(batch, propertyIndex, text);
            }
            strAccessor.KeepAlive();
            NativeCall.ThrowIfErrorCode(code);
        }
        else if (typeof(T) == typeof(byte[]))
        {
            var bytesAccessor = Unsafe.As<Accessor<T>, Accessor<byte[]>>(ref accessor);
            var span = bytesAccessor.GetBytesSpan();
            FactsErrorCode code;
            fixed (byte* ptr = span)
            {
                var text = NativeText.FromBytes(ptr, span.Length);
                code = NativeMethods.BatchSetText(batch, propertyIndex, text);
            }
            bytesAccessor.KeepAlive();
            NativeCall.ThrowIfErrorCode(code);
        }
        else if (typeof(T) == typeof(FileContent))
        {
            var fileAccessor = Unsafe.As<Accessor<T>, Accessor<FileContent>>(ref accessor);
            var fileData = fileAccessor.GetNativeFile();
            var nativeFile = fileData.File;
            var code = NativeMethods.BatchSetFile(
                batch,
                propertyIndex,
                folder: fileData.Folder,
                path: fileData.Path,
                in nativeFile);
            fileAccessor.KeepAlive();
            NativeCall.ThrowIfErrorCode(code);
        }
        else
        {
            WriteBatchValueDirect(batch, propertyIndex, accessor.GetValue());
        }
    }

    internal static T ReadValue<T>(
        nint data,
        uint row,
        uint property,
        SchemaModel schema) where T : notnull
    {
        var value = ReadValueCore<T>(data, row: row, property: property, schema, out var present);
        if (!present)
        {
            var message = $"Required property {property} is missing in row {row}.";
            throw new EngineBugException(message);
        }
        return value;
    }

    internal static T? ReadOptionalStruct<T>(
        nint data,
        uint row,
        uint property,
        SchemaModel schema) where T : struct
    {
        var value = ReadValueCore<T>(data, row: row, property: property, schema, out var present);
        if (present)
        {
            return value;
        }
        return null;
    }

    internal static unsafe T ReadValueCore<T>(
        nint data,
        uint row,
        uint property,
        SchemaModel schema,
        out bool present) where T : notnull
    {
        if (typeof(T) == typeof(int))
        {
            var code = NativeMethods.GetInteger(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var v,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present ? checked((int) v) : 0;
            return Unsafe.As<int, T>(ref result);
        }
        if (typeof(T) == typeof(long))
        {
            var code = NativeMethods.GetInteger(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var v,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present ? v : 0L;
            return Unsafe.As<long, T>(ref result);
        }
        if (typeof(T) == typeof(bool))
        {
            var code = NativeMethods.GetInteger(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var v,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present && v != 0;
            return Unsafe.As<bool, T>(ref result);
        }
        if (typeof(T) == typeof(DateOnly))
        {
            var code = NativeMethods.GetInteger(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var v,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present ? DateOnly.FromDayNumber(checked((int) v)) : default;
            return Unsafe.As<DateOnly, T>(ref result);
        }
        if (typeof(T).IsEnum)
        {
            var code = NativeMethods.GetInteger(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var v,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            if (!present)
            {
                return default!;
            }
            var underlying = Enum.GetUnderlyingType(typeof(T));
            object converted = underlying == typeof(ulong)
                ? unchecked((ulong) v)
                : Convert.ChangeType(v, underlying, CultureInfo.InvariantCulture);
            return (T) Enum.ToObject(typeof(T), converted);
        }
        if (typeof(T) == typeof(DateTimeOffset))
        {
            var code = NativeMethods.GetTimestamp(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var v,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present ? FromUnixTicks(v.Ticks) : default;
            return Unsafe.As<DateTimeOffset, T>(ref result);
        }
        if (typeof(T) == typeof(Guid))
        {
            var code = NativeMethods.GetText(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var text,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present ? new Guid(text.AsSpan()) : Guid.Empty;
            return Unsafe.As<Guid, T>(ref result);
        }
        if (typeof(T) == typeof(string))
        {
            var code = NativeMethods.GetText(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var text,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present ? text.ToString() : string.Empty;
            return Unsafe.As<string, T>(ref result);
        }
        if (typeof(T) == typeof(byte[]))
        {
            var code = NativeMethods.GetText(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var text,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present ? text.AsSpan().ToArray() : [];
            return Unsafe.As<byte[], T>(ref result);
        }
        if (typeof(T) == typeof(FileContent))
        {
            var code = NativeMethods.GetFile(
                data,
                rowSet: 0,
                property: property,
                row: row,
                folder: out var folder,
                path: out var path,
                fullPath: out _,
                file: out var file,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            if (!present)
            {
                return default!;
            }
            InputFolder? inputFolder = null;
            if (folder.Length != 0)
            {
                inputFolder = schema.GetInputFolder(folder.ToString());
            }
            var modifiedAt = FromUnixTicks(file.ModifiedAt.Ticks);
            var hash = new Hash<byte[]>(in file.Hash);
            var result = new FileContent(
                inputFolder,
                path.ToString(),
                file.Size,
                modifiedAt,
                hash);
            return Unsafe.As<FileContent, T>(ref result);
        }
        if (typeof(T) == typeof(Hash<string>))
        {
            var code = NativeMethods.GetHash(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var h,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present ? new Hash<string>(in h) : default;
            return Unsafe.As<Hash<string>, T>(ref result);
        }
        if (typeof(T) == typeof(Hash<byte[]>))
        {
            var code = NativeMethods.GetHash(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var h,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present ? new Hash<byte[]>(in h) : default;
            return Unsafe.As<Hash<byte[]>, T>(ref result);
        }
        if (typeof(T) == typeof(Fingerprint<string>))
        {
            var code = NativeMethods.GetFingerprint(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var fp,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present ? Fingerprint<string>.FromRaw(fp.AsSpan()) : default;
            return Unsafe.As<Fingerprint<string>, T>(ref result);
        }
        if (typeof(T) == typeof(Fingerprint<byte[]>))
        {
            var code = NativeMethods.GetFingerprint(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out var fp,
                present: out var p);
            NativeCall.ThrowIfErrorCode(code);
            present = p != 0;
            var result = present ? Fingerprint<byte[]>.FromRaw(fp.AsSpan()) : default;
            return Unsafe.As<Fingerprint<byte[]>, T>(ref result);
        }

        var message = $"Unsupported property type '{typeof(T).FullName}'.";
        throw new ArgumentException(message);
    }

    internal static unsafe bool IsPresent(
        nint data,
        uint row,
        uint property,
        FactsType type,
        FactsKeep keep)
    {
        uint present;
        if (keep == FactsKeep.Hash)
        {
            var code = NativeMethods.GetHash(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out _,
                present: out present);
            NativeCall.ThrowIfErrorCode(code);
            if (present != 0)
            {
                return true;
            }
            return false;
        }
        if (keep == FactsKeep.Fingerprint)
        {
            var code = NativeMethods.GetFingerprint(
                data,
                rowSet: 0,
                property: property,
                row: row,
                value: out _,
                present: out present);
            NativeCall.ThrowIfErrorCode(code);
            if (present != 0)
            {
                return true;
            }
            return false;
        }
        switch (type)
        {
            case FactsType.Integer:
            case FactsType.Boolean:
                var code = NativeMethods.GetInteger(
                    data,
                    rowSet: 0,
                    property: property,
                    row: row,
                    value: out _,
                    present: out present);
                NativeCall.ThrowIfErrorCode(code);
                if (present != 0)
                {
                    return true;
                }
                return false;
            case FactsType.Timestamp:
                var tsCode = NativeMethods.GetTimestamp(
                    data,
                    rowSet: 0,
                    property: property,
                    row: row,
                    value: out _,
                    present: out present);
                NativeCall.ThrowIfErrorCode(tsCode);
                if (present != 0)
                {
                    return true;
                }
                return false;
            case FactsType.Text:
            case FactsType.Bytes:
                var txtCode = NativeMethods.GetText(
                    data,
                    rowSet: 0,
                    property: property,
                    row: row,
                    value: out _,
                    present: out present);
                NativeCall.ThrowIfErrorCode(txtCode);
                if (present != 0)
                {
                    return true;
                }
                return false;
            case FactsType.File:
                var fileCode = NativeMethods.GetFile(
                    data,
                    rowSet: 0,
                    property: property,
                    row: row,
                    folder: out _,
                    path: out _,
                    fullPath: out _,
                    file: out _,
                    present: out present);
                NativeCall.ThrowIfErrorCode(fileCode);
                if (present != 0)
                {
                    return true;
                }
                return false;
            default:
                var message = $"Unknown property type: {type}.";
                throw new EngineBugException(message);
        }
    }

    internal static object ReadValueBoxed(
        nint data,
        uint row,
        uint property,
        Type clrType,
        SchemaModel schema)
    {
        var method = ReadValueMethod.MakeGenericMethod(clrType);
        return method.Invoke(obj: null, parameters: [data, row, property, schema])!;
    }

    internal static object? ReadOptionalValueBoxed(
        nint data,
        uint row,
        uint property,
        Type clrType,
        SchemaModel schema)
    {
        var nonNull = Nullable.GetUnderlyingType(clrType) ?? clrType;
        if (nonNull.IsValueType)
        {
            var method = ReadOptionalStructMethod.MakeGenericMethod(nonNull);
            var optionalResult = method.Invoke(obj: null, parameters: [data, row, property, schema]);
            return optionalResult;
        }
        var args = new object[] { data, row, property, schema, false };
        var result = ReadValueCoreMethod
            .MakeGenericMethod(nonNull)
            .Invoke(obj: null, parameters: args);
        if ((bool) args[4])
        {
            return result;
        }
        return null;
    }

    private static readonly MethodInfo ReadValueMethod =
        typeof(PropertyCodec).GetMethod(nameof(ReadValue), BindingFlags.Static | BindingFlags.NonPublic)!;

    private static readonly MethodInfo ReadOptionalStructMethod =
        typeof(PropertyCodec).GetMethod(nameof(ReadOptionalStruct), BindingFlags.Static | BindingFlags.NonPublic)!;

    private static readonly MethodInfo ReadValueCoreMethod =
        typeof(PropertyCodec).GetMethod(nameof(ReadValueCore), BindingFlags.Static | BindingFlags.NonPublic)!;
}

internal enum FactValueKind
{
    Missing = 0,
    Integer = 1,
    Timestamp = 2,
    Text = 3,
    Bytes = 4,
    Hash = 5,
    Fingerprint = 6,
    File = 7,
}

internal readonly struct FactValue
{
    internal readonly FactValueKind Kind;
    internal readonly long IntValue;
    internal readonly byte[] Bytes;
    internal readonly NativeHash HashValue;
    internal readonly FileContent? FileValue;

    private FactValue(
        FactValueKind kind,
        long intValue = 0,
        byte[]? bytes = null,
        NativeHash hashValue = default,
        FileContent? fileValue = null)
    {
        Kind = kind;
        IntValue = intValue;
        Bytes = bytes ?? [];
        HashValue = hashValue;
        FileValue = fileValue;
    }

    internal static FactValue Missing => default;
    internal static FactValue FromInteger(long v) => new(FactValueKind.Integer, intValue: v);
    internal static FactValue FromTimestamp(long ticks) => new(FactValueKind.Timestamp, intValue: ticks);
    internal static FactValue FromText(string s) => new(FactValueKind.Text, bytes: NativeCall.ToUtf8Bytes(s));
    internal static FactValue FromText(ReadOnlySpan<char> chars)
    {
        if (chars.IsEmpty)
        {
            return new FactValue(FactValueKind.Text, bytes: []);
        }
        return new FactValue(FactValueKind.Text, bytes: Encoding.UTF8.GetBytes(chars.ToString()));
    }
    internal static FactValue FromTextBytes(byte[] utf8) => new(FactValueKind.Text, bytes: utf8);
    internal static FactValue FromBytes(ReadOnlySpan<byte> bytes) =>
        new(FactValueKind.Bytes, bytes: bytes.ToArray());
    internal static FactValue FromBytes(byte[] bytes) =>
        new(FactValueKind.Bytes, bytes: bytes.ToArray());
    internal static FactValue FromGuid(Guid g)
    {
        var bytes = new byte[16];
        g.TryWriteBytes(bytes);
        return new FactValue(FactValueKind.Bytes, bytes: bytes);
    }
    internal static FactValue FromHash(NativeHash hash) => new(FactValueKind.Hash, hashValue: hash);
    internal static FactValue FromFingerprint(ReadOnlySpan<byte> fp) =>
        new(FactValueKind.Fingerprint, bytes: fp.ToArray());
    internal static FactValue FromFingerprint(byte[] fp) =>
        new(FactValueKind.Fingerprint, bytes: fp);
    internal static FactValue FromFile(FileContent file) => new(FactValueKind.File, fileValue: file);
}
