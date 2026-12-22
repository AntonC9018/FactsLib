using FactsLib.Native;

namespace FactsLib;

/// <summary>A typed partition key declaration.</summary>
public readonly struct PartitionKey<TKey> where TKey : notnull
{
    internal readonly KindSchema? Schema;

    internal PartitionKey(KindSchema schema)
    {
        Schema = schema;
    }
}

/// <summary>An untyped partition key declaration.</summary>
public readonly struct PartitionKey
{
    internal readonly KindSchema? Schema;

    internal PartitionKey(KindSchema schema)
    {
        Schema = schema;
    }

    /// <summary>Adds a property to the partition key.</summary>
    public PropertyId<T> AddProperty<T>(string name) where T : notnull
    {
        var property = RequireSchema()
            .Declare<T>(name, FactsPropertyFlags.Key);
        return new PropertyId<T>(property);
    }

    /// <summary>Starts building a partition key value.</summary>
    public PartitionKeyBuilder NewKey() => new(RequireSchema());

    private KindSchema RequireSchema()
    {
        if (Schema is null)
        {
            throw new InvalidOperationException("PartitionKey is not initialized.");
        }
        return Schema;
    }
}

/// <summary>Builds an untyped partition key value.</summary>
public sealed class PartitionKeyBuilder
{
    internal readonly KindSchema Schema;
    internal readonly FactRowBuffer Buffer;

    internal PartitionKeyBuilder(KindSchema schema)
    {
        Schema = schema;
        Buffer = new FactRowBuffer(schema);
    }

    /// <summary>Sets a partition key property.</summary>
    public PartitionKeyBuilder Set<T>(PropertyId<T> property, T value) where T : notnull
    {
        Buffer.Set(property.Property, value);
        return this;
    }

    /// <summary>Copies a partition key property from an accessor.</summary>
    public PartitionKeyBuilder Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull
    {
        Buffer.SetFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets a text partition key property.</summary>
    public PartitionKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<char> value)
    {
        Buffer.SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets a text partition key property from UTF-8 bytes.</summary>
    public PartitionKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        Buffer.SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets a bytes partition key property.</summary>
    public PartitionKeyBuilder Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        Buffer.SetBytes(property.Property, value);
        return this;
    }
}
