using System.Runtime.InteropServices;
using FactsLib.Generated;
using FactsLib.Native;

namespace FactsLib;

internal sealed class KindSchema
{
    private readonly List<PropertySchema> _properties = [];
    private readonly Dictionary<string, PropertySchema> _propertiesByName = new(StringComparer.Ordinal);
    private readonly List<PropertySchema> _keyProperties = [];
    private int[] _keyPropertyIndices = [];
    private ByHandFactCodec? _byHandCodec;
    private Func<RowLocation, object>? _reader;

    internal KindSchema(
        SchemaModel ownerSchema,
        NativeKindId nativeId,
        string name,
        Type? clrType,
        object? shape,
        bool isPartitionKey)
    {
        OwnerSchema = ownerSchema;
        NativeId = nativeId;
        Name = name;
        ClrType = clrType;
        Shape = shape;
        IsPartitionKey = isPartitionKey;
    }

    internal SchemaModel OwnerSchema { get; }
    internal string Name { get; }
    internal Type? ClrType { get; }
    internal object? Shape { get; }
    internal bool IsPartitionKey { get; }
    internal NativeKindId NativeId { get; }
    internal IReadOnlyList<PropertySchema> Properties => _properties;
    internal int[] KeyPropertyIndices => _keyPropertyIndices;

    internal PropertySchema AddProperty(
        string name,
        Type clrType,
        PropertyCodec codec,
        FactsPropertyFlags flags)
    {
        OwnerSchema.ThrowIfFrozen();
        if (_propertiesByName.ContainsKey(name))
        {
            var message = $"Property '{name}' is already declared on '{Name}'.";
            throw new InvalidOperationException(message);
        }
        var prop = new PropertySchema(this, _properties.Count, name, clrType, codec, flags);
        _properties.Add(prop);
        _propertiesByName.Add(name, prop);
        if ((flags & FactsPropertyFlags.Key) != 0)
        {
            Array.Resize(ref _keyPropertyIndices, _keyPropertyIndices.Length + 1);
            _keyPropertyIndices[^1] = prop.Index;
            _keyProperties.Add(prop);
        }
        return prop;
    }

    internal ReadOnlySpan<PropertySchema> AllProperties => CollectionsMarshal.AsSpan(_properties);

    internal ReadOnlySpan<PropertySchema> KeyProperties => CollectionsMarshal.AsSpan(_keyProperties);

    internal ReadOnlySpan<PropertySchema> GetPropertyRange(NativePropertyId start, int count)
    {
        var end = (long) start.Number + count;
        if (end > _properties.Count)
        {
            var message = $"Property range [{start.Number}..{end}) is out of range for kind '{Name}'.";
            throw new EngineBugException(message);
        }
        return AllProperties.Slice(start: (int) start.Number, length: count);
    }

    /// <summary>Adds a property declared by the host.</summary>
    internal PropertySchema Declare<T>(string name, FactsPropertyFlags flags)
    {
        ArgumentException.ThrowIfNullOrEmpty(name);
        ThrowIfNullable<T>(flags);
        return AddProperty(name, typeof(T), PropertyCodec<T>.Required, flags);
    }

    private static void ThrowIfNullable<T>(FactsPropertyFlags flags)
    {
        if (Nullable.GetUnderlyingType(typeof(T)) is not { } type)
        {
            return;
        }
        var isKey = (flags & FactsPropertyFlags.Key) != 0;
        var advice = isKey
            ? $"A key property always has a value, so use '{type.Name}'."
            : $"Use AddOptionalProperty<{type.Name}> for a property that may be missing.";
        var message = $"A property cannot have the nullable type '{type.Name}?'. {advice}";
        throw new ArgumentException(message);
    }

    /// <summary>Adds the properties declared by generated code.</summary>
    internal void AddProperties(ShapeBuilder declared)
    {
        foreach (var property in declared.Properties)
        {
            var added = AddProperty(property.Name, property.ClrType, property.Codec, property.Flags);
            added.IsClrMapped = true;
        }
    }

    internal bool TryGetProperty(string name, out PropertySchema property) =>
        _propertiesByName.TryGetValue(name, out property!);

    internal void FinalizeAndValidate()
    {
        if (ClrType is not null && Shape is null && !IsPartitionKey)
        {
            _byHandCodec = ByHandFactCodec.Build(ClrType, this);
        }
    }

    internal void WriteObject<TFact>(TFact value, IShapeTarget target) where TFact : notnull
    {
        if (Shape is FactShape<TFact> factShape)
        {
            factShape.Write(value, new ShapeWriter(target));
            return;
        }
        if (_byHandCodec is not null)
        {
            _byHandCodec.Write(value, target);
            return;
        }
        var message = $"Kind '{Name}' has no writer for '{typeof(TFact).FullName}'.";
        throw new InvalidOperationException(message);
    }

    internal void WritePartitionKey<TKey>(TKey key, IShapeTarget target) where TKey : notnull
    {
        if (Shape is PartitionKeyShape<TKey> pkShape)
        {
            pkShape.Write(key, new ShapeWriter(target));
            return;
        }
        if (PropertyCodec<TKey>.Instance is not null)
        {
            target.SetValue(0, key);
            return;
        }
        var message = $"Partition key has no writer for '{typeof(TKey).FullName}'.";
        throw new InvalidOperationException(message);
    }

    /// <summary>Tells how to read a fact without knowing its class when compiling.</summary>
    internal void SetReader<TFact>() where TFact : notnull
    {
        _reader = static row => row.ToFact<TFact>()
            .GetValue();
    }

    /// <summary>Copies a fact as an object of its class, or returns an <see cref="Accessor" /> if it has none.</summary>
    internal object ReadObject(RowLocation row) => _reader is { } read ? read(row) : row.ToFact();

    internal object ReadByHand(RowLocation row)
    {
        return RequireByHandCodec()
            .Read(row);
    }

    /// <summary>Reads a nested object, whose path is such as "Page".</summary>
    internal object ReadNestedByHand(RowLocation row, string path)
    {
        return RequireByHandCodec()
            .ReadNested(row, path);
    }

    private ByHandFactCodec RequireByHandCodec()
    {
        if (_byHandCodec is null)
        {
            var message = $"Kind '{Name}' has no by-hand reader.";
            throw new InvalidOperationException(message);
        }
        return _byHandCodec;
    }

    internal bool HasByHandReader => _byHandCodec is not null;
}

internal sealed class PropertySchema
{
    internal PropertySchema(
        KindSchema kind,
        int index,
        string name,
        Type clrType,
        PropertyCodec codec,
        FactsPropertyFlags flags)
    {
        Kind = kind;
        Index = index;
        Name = name;
        ClrType = clrType;
        Codec = codec;
        Flags = flags;
        NativeId = new NativePropertyId((uint) index);
    }

    internal KindSchema Kind { get; }
    internal int Index { get; }
    internal NativePropertyId NativeId { get; }
    internal string Name { get; }
    internal Type ClrType { get; }
    internal PropertyCodec Codec { get; }
    internal PropertyDescriptor Descriptor => Codec.Descriptor;
    internal FactsPropertyFlags Flags { get; }
    internal bool IsClrMapped { get; set; }
    /// <summary>Checks the property of a property id, which is <c>null</c> if the id is not initialized.</summary>
    internal static PropertySchema Require(PropertySchema? property)
    {
        if (property is null)
        {
            throw new ArgumentException("PropertyId is not initialized.");
        }
        return property;
    }

    internal static PropertySchema Require(PropertySchema? property, KindSchema expected)
    {
        var required = Require(property);
        if (!ReferenceEquals(objA: required.Kind, objB: expected))
        {
            var message = $"Property '{required.Name}' belongs to kind '{required.Kind.Name}', not '{expected.Name}'.";
            throw new ArgumentException(message);
        }
        return required;
    }

    internal bool IsKey => (Flags & FactsPropertyFlags.Key) != 0;
    internal bool IsOptional => (Flags & FactsPropertyFlags.Optional) != 0;
}
