using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// Declares the properties of a partition key without a class. It converts to the <see cref="PartitionKey" />,
/// which makes values of the key.
/// </summary>
public sealed class PartitionKeyBuilder
{
    private readonly KindSchema _schema;

    internal PartitionKeyBuilder(KindSchema schema)
    {
        _schema = schema;
    }

    /// <summary>Adds a property to the partition key.</summary>
    public PropertyId<T> AddProperty<T>(string name) where T : notnull
    {
        var property = _schema.Declare<T>(name, FactsPropertyFlags.Key);
        return new PropertyId<T>(property);
    }

    /// <summary>Returns the declared partition key.</summary>
    public static implicit operator PartitionKey(PartitionKeyBuilder builder)
    {
        ArgumentNullException.ThrowIfNull(builder);
        return new(builder._schema);
    }
}
