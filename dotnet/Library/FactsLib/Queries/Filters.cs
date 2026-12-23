using System.ComponentModel;

namespace FactsLib;

/// <summary>Extension methods for building property filters.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class Filters
{
    extension<T>(PropertyId<T> property) where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(T value) =>
            Filter.EqualToValue(property.Property, value);

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(Accessor<T> value) =>
            Filter.EqualTo(property.Property, value.ToFactValue());
    }

    extension<T>(OptionalPropertyId<T> property) where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(T value) =>
            Filter.EqualToValue(property.Property, value);

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(Accessor<T> value) =>
            Filter.EqualTo(property.Property, value.ToFactValue());
    }

    extension(PropertyId<string> property)
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<char> value) =>
            Filter.EqualTo(property.Property, FactValue.FromText(value));

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> utf8) =>
            Filter.EqualTo(property.Property, FactValue.FromBytes(utf8));
    }

    extension(OptionalPropertyId<string> property)
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<char> value) =>
            Filter.EqualTo(property.Property, FactValue.FromText(value));

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> utf8) =>
            Filter.EqualTo(property.Property, FactValue.FromBytes(utf8));
    }

    extension(PropertyId<byte[]> property)
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> value) =>
            Filter.EqualTo(property.Property, FactValue.FromBytes(value));
    }

    extension(OptionalPropertyId<byte[]> property)
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> value) =>
            Filter.EqualTo(property.Property, FactValue.FromBytes(value));
    }

    extension<TFact, T>(PropertyId<TFact, T> property) where TFact : notnull where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(T value) =>
            new(Filter.EqualToValue(property.Property, value));

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(Accessor<T> value)
        {
            var filter = Filter.EqualTo(property.Property, value.ToFactValue());
            return new Filter<TFact>(filter);
        }
    }

    extension<TFact, T>(OptionalPropertyId<TFact, T> property) where TFact : notnull where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(T value) =>
            new(Filter.EqualToValue(property.Property, value));

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(Accessor<T> value)
        {
            var filter = Filter.EqualTo(property.Property, value.ToFactValue());
            return new Filter<TFact>(filter);
        }
    }

    extension<TFact>(PropertyId<TFact, string> property) where TFact : notnull
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<char> value) =>
            new(Filter.EqualTo(property.Property, FactValue.FromText(value)));

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> utf8) =>
            new(Filter.EqualTo(property.Property, FactValue.FromBytes(utf8)));
    }

    extension<TFact>(OptionalPropertyId<TFact, string> property) where TFact : notnull
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<char> value) =>
            new(Filter.EqualTo(property.Property, FactValue.FromText(value)));

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> utf8) =>
            new(Filter.EqualTo(property.Property, FactValue.FromBytes(utf8)));
    }

    extension<TFact>(PropertyId<TFact, byte[]> property) where TFact : notnull
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> value) =>
            new(Filter.EqualTo(property.Property, FactValue.FromBytes(value)));
    }

    extension<TFact>(OptionalPropertyId<TFact, byte[]> property) where TFact : notnull
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> value) =>
            new(Filter.EqualTo(property.Property, FactValue.FromBytes(value)));
    }

    extension<TFact>(PropertyId<TFact, FileContent> property) where TFact : notnull
    {
        /// <summary>Matches facts where this file property has the given hash.</summary>
        public Filter<TFact> EqualTo(Hash<byte[]> hash) =>
            new(Filter.EqualToValue(property.Property, hash));

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(FileContent file) => throw null!;

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(Accessor<FileContent> file) => throw null!;
    }

    extension<TFact>(OptionalPropertyId<TFact, FileContent> property) where TFact : notnull
    {
        /// <summary>Matches facts where this file property has the given hash.</summary>
        public Filter<TFact> EqualTo(Hash<byte[]> hash) =>
            new(Filter.EqualToValue(property.Property, hash));

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(FileContent file) => throw null!;

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(Accessor<FileContent> file) => throw null!;
    }

    extension(PropertyId<FileContent> property)
    {
        /// <summary>Matches facts where this file property has the given hash.</summary>
        public Filter EqualTo(Hash<byte[]> hash) =>
            Filter.EqualToValue(property.Property, hash);

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(FileContent file) => throw null!;

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(Accessor<FileContent> file) => throw null!;
    }

    extension(OptionalPropertyId<FileContent> property)
    {
        /// <summary>Matches facts where this file property has the given hash.</summary>
        public Filter EqualTo(Hash<byte[]> hash) =>
            Filter.EqualToValue(property.Property, hash);

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(FileContent file) => throw null!;

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(Accessor<FileContent> file) => throw null!;
    }
}
