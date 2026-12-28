using System.ComponentModel;

namespace FactsLib;

/// <summary>Extension methods for reading optional struct properties.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalStructValues
{
    extension(Accessor accessor)
    {
        /// <summary>Reads an optional value-type property, or <c>null</c> if missing.</summary>
        public T? GetValue<T>(OptionalPropertyId<T> property) where T : struct =>
            accessor.ReadOptionalStructProperty(property);
    }

    extension<TFact>(Accessor<TFact> accessor) where TFact : notnull
    {
        /// <summary>Reads an optional value-type property, or <c>null</c> if missing.</summary>
        public T? GetValue<T>(OptionalPropertyId<TFact, T> property) where T : struct =>
            accessor.ReadOptionalStructProperty(property);
    }
}

/// <summary>Extension methods for reading optional reference-type properties.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalClassValues
{
    extension(Accessor accessor)
    {
        /// <summary>Reads an optional reference-type property, or <c>null</c> if missing.</summary>
        public T? GetValue<T>(OptionalPropertyId<T> property) where T : class =>
            accessor.ReadOptionalClassProperty(property);
    }

    extension<TFact>(Accessor<TFact> accessor) where TFact : notnull
    {
        /// <summary>Reads an optional reference-type property, or <c>null</c> if missing.</summary>
        public T? GetValue<T>(OptionalPropertyId<TFact, T> property) where T : class =>
            accessor.ReadOptionalClassProperty(property);
    }
}

/// <summary>Extension members for <see cref="Accessor{T}" /> of <see cref="string" />.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class TextAccessors
{
    extension(Accessor<string> text)
    {
        /// <summary>The UTF-8 bytes of this text inside the engine's memory.</summary>
        /// <remarks>
        /// The span is not checked and does not keep that memory alive. Use it only while something else still
        /// refers to the fact, and before its chunk ends. Disposing the engine does not free the memory.
        /// </remarks>
        public ReadOnlySpan<byte> GetRawUtf8() => text.GetSpan();
    }
}

/// <summary>Extension members for <see cref="Accessor{T}" /> of <see cref="T:byte[]" />.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class BytesAccessors
{
    extension(Accessor<byte[]> bytes)
    {
        /// <summary>The raw bytes inside the engine's memory.</summary>
        /// <remarks>
        /// The span is not checked and does not keep that memory alive. Use it only while something else still
        /// refers to the fact, and before its chunk ends. Disposing the engine does not free the memory.
        /// </remarks>
        public ReadOnlySpan<byte> GetRawBytes() => bytes.GetSpan();
    }
}

/// <summary>Extension members for <see cref="Accessor{T}" /> of <see cref="FactFile" />.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class FileAccessors
{
    extension(Accessor<FactFile> file)
    {
        /// <inheritdoc cref="FactFile.OpenRead" />
        public Stream OpenRead() => file.GetValue().OpenRead();

        /// <summary>The declared input folder, or <c>null</c> for a file written by a job.</summary>
        public InputFolder? Folder
        {
            get
            {
                using var cell = file.GetCell();
                return cell.GetFile()
                    .GetInputFolder(cell.Schema);
            }
        }

        /// <summary>The file path relative to the folder as an in-place text accessor.</summary>
        public Accessor<string> Path => file.GetFilePath();

        /// <summary>The file size in bytes.</summary>
        public long Size
        {
            get
            {
                using var cell = file.GetCell();
                return cell.GetFile().File.Size;
            }
        }

        /// <summary>The file's last modification time in UTC.</summary>
        public DateTimeOffset ModifiedAt
        {
            get
            {
                using var cell = file.GetCell();
                return PropertyCodec.FromUnixTicks(cell.GetFile().File.ModifiedAt.Ticks);
            }
        }

        /// <summary>The BLAKE3-256 hash of the file's contents.</summary>
        public Hash<byte[]> Hash
        {
            get
            {
                using var cell = file.GetCell();
                return cell.GetFile().ContentHash;
            }
        }
    }
}
