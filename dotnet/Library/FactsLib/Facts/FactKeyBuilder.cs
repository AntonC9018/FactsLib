namespace FactsLib;

/// <summary>Builds a key for an untyped fact kind. Key properties are never optional.</summary>
public sealed class FactKeyBuilder : IFactKey
{
    internal readonly FactRowBuffer Buffer;

    internal FactKeyBuilder(KindSchema schema)
    {
        Buffer = new FactRowBuffer(schema, keyOnly: true);
    }

    /// <summary>Sets a key property value.</summary>
    public FactKeyBuilder Set<T>(PropertyId<T> property, T value) where T : notnull
    {
        Buffer.Set(property.Property, value);
        return this;
    }

    /// <summary>Copies a key property value from an accessor.</summary>
    public FactKeyBuilder Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull
    {
        Buffer.SetFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets a text key property value.</summary>
    public FactKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<char> value)
    {
        Buffer.SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets a text key property value from UTF-8 bytes.</summary>
    public FactKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        Buffer.SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets a bytes key property value.</summary>
    public FactKeyBuilder Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        Buffer.SetBytes(property.Property, value);
        return this;
    }

    void IFactKey.WriteToBatch(SchemaModel schema, nint batch) => Buffer.WriteKeyToBatch(schema, batch);

    FactKey IFactKey.Copy() => this;

    /// <summary>Snapshots the builder into an untyped <see cref="FactKey" />.</summary>
    public static implicit operator FactKey(FactKeyBuilder key) =>
        new(key.Buffer.SnapshotKey());
}

/// <summary>Builds a key for a fact kind bound to <typeparamref name="TFact" />.</summary>
public sealed class FactKeyBuilder<TFact> : IFactKey<TFact> where TFact : notnull
{
    internal readonly FactRowBuffer Buffer;

    internal FactKeyBuilder(KindSchema schema)
    {
        Buffer = new FactRowBuffer(schema, keyOnly: true);
    }

    /// <summary>Sets a key property value.</summary>
    public FactKeyBuilder<TFact> Set<T>(PropertyId<TFact, T> property, T value) where T : notnull
    {
        Buffer.Set(property.Property, value);
        return this;
    }

    /// <summary>Copies a key property value from an accessor.</summary>
    public FactKeyBuilder<TFact> Set<T>(PropertyId<TFact, T> property, Accessor<T> value) where T : notnull
    {
        Buffer.SetFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets a text key property value.</summary>
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<char> value)
    {
        Buffer.SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets a text key property value from UTF-8 bytes.</summary>
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<byte> utf8)
    {
        Buffer.SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets a bytes key property value.</summary>
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value)
    {
        Buffer.SetBytes(property.Property, value);
        return this;
    }

    void IFactKey.WriteToBatch(SchemaModel schema, nint batch) => Buffer.WriteKeyToBatch(schema, batch);

    FactKey IFactKey.Copy() => this;

    /// <summary>Snapshots the builder into a typed <see cref="FactKey{TFact}" />.</summary>
    public static implicit operator FactKey<TFact>(FactKeyBuilder<TFact> key) =>
        new(key.Buffer.SnapshotKey());

    /// <summary>Snapshots the builder into an untyped <see cref="FactKey" />.</summary>
    public static implicit operator FactKey(FactKeyBuilder<TFact> key) =>
        new(key.Buffer.SnapshotKey());
}
