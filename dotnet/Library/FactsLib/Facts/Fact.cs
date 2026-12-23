using System.Runtime.CompilerServices;

namespace FactsLib;

/// <summary>A fact being filled in by hand. Copies every value it is given.</summary>
[CodingRules.ConfigurationBuilder]
public readonly struct Fact : IBufferedFact
{
    internal readonly FactRowBuffer? Buffer;

    internal Fact(KindSchema kind)
    {
        Buffer = new FactRowBuffer(kind);
    }

    internal Fact(FactRowBuffer? buffer)
    {
        Buffer = buffer;
    }

    /// <summary>The fact kind of this fact.</summary>
    public FactKind Kind
    {
        get
        {
            if (Buffer is null)
            {
                return default;
            }
            return new FactKind(Buffer.Kind);
        }
    }

    FactRowBuffer IBufferedFact.RequireBuffer() => RequireBuffer();

    internal FactRowBuffer RequireBuffer()
    {
        if (Buffer is null)
        {
            throw new ArgumentException("Fact is not initialized.");
        }
        return Buffer;
    }

    /// <summary>Sets a required property value.</summary>
    public Fact Set<T>(PropertyId<T> property, T value) where T : notnull
    {
        RequireBuffer()
            .Set(property.Property, value);
        return this;
    }

    /// <summary>Copies a required property value from an accessor.</summary>
    public Fact Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull
    {
        RequireBuffer()
            .SetFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional value-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact Set<T>(OptionalPropertyId<T> property, T? value) where T : struct
    {
        RequireBuffer()
            .SetOptional(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional reference-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact Set<T>(OptionalPropertyId<T> property, T? value) where T : class
    {
        RequireBuffer()
            .SetOptional(property.Property, value);
        return this;
    }

    /// <summary>Copies an optional property from an accessor, or clears it when <c>null</c>.</summary>
    public Fact Set<T>(OptionalPropertyId<T> property, Accessor<T>? value) where T : notnull
    {
        RequireBuffer()
            .SetOptionalFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets a required text property.</summary>
    public Fact Set(PropertyId<string> property, ReadOnlySpan<char> value)
    {
        RequireBuffer()
            .SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets a required text property from UTF-8 bytes.</summary>
    public Fact Set(PropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        RequireBuffer()
            .SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets a required bytes property.</summary>
    public Fact Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        RequireBuffer()
            .SetBytes(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional text property.</summary>
    public Fact Set(OptionalPropertyId<string> property, ReadOnlySpan<char> value)
    {
        RequireBuffer()
            .SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional text property from UTF-8 bytes.</summary>
    public Fact Set(OptionalPropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        RequireBuffer()
            .SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets an optional bytes property.</summary>
    public Fact Set(OptionalPropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        RequireBuffer()
            .SetBytes(property.Property, value);
        return this;
    }
}

/// <summary>A fact of <typeparamref name="TFact" /> with optional extra properties.</summary>
[CodingRules.ConfigurationBuilder]
public readonly struct Fact<TFact> : IBufferedFact where TFact : notnull
{
    internal readonly FactRowBuffer? Buffer;

    internal Fact(FactRowBuffer buffer)
    {
        Buffer = buffer;
    }

    FactRowBuffer IBufferedFact.RequireBuffer() => RequireBuffer();

    internal FactRowBuffer RequireBuffer()
    {
        if (Buffer is null)
        {
            var message = $"Fact<{typeof(TFact).Name}> is not initialized.";
            throw new ArgumentException(message);
        }
        return Buffer;
    }

    /// <summary>Sets a required property value.</summary>
    public Fact<TFact> Set<T>(PropertyId<TFact, T> property, T value) where T : notnull
    {
        RequireBuffer()
            .Set(property.Property, value);
        return this;
    }

    /// <summary>Copies a required property value from an accessor.</summary>
    public Fact<TFact> Set<T>(PropertyId<TFact, T> property, Accessor<T> value) where T : notnull
    {
        RequireBuffer()
            .SetFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional value-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, T? value) where T : struct
    {
        RequireBuffer()
            .SetOptional(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional reference-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, T? value) where T : class
    {
        RequireBuffer()
            .SetOptional(property.Property, value);
        return this;
    }

    /// <summary>Copies an optional property from an accessor, or clears it when <c>null</c>.</summary>
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, Accessor<T>? value) where T : notnull
    {
        RequireBuffer()
            .SetOptionalFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets a required text property.</summary>
    public Fact<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<char> value)
    {
        RequireBuffer()
            .SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets a required text property from UTF-8 bytes.</summary>
    public Fact<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<byte> utf8)
    {
        RequireBuffer()
            .SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets a required bytes property.</summary>
    public Fact<TFact> Set(PropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value)
    {
        RequireBuffer()
            .SetBytes(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional text property.</summary>
    public Fact<TFact> Set(OptionalPropertyId<TFact, string> property, ReadOnlySpan<char> value)
    {
        RequireBuffer()
            .SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional text property from UTF-8 bytes.</summary>
    public Fact<TFact> Set(OptionalPropertyId<TFact, string> property, ReadOnlySpan<byte> utf8)
    {
        RequireBuffer()
            .SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets an optional bytes property.</summary>
    public Fact<TFact> Set(OptionalPropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value)
    {
        RequireBuffer()
            .SetBytes(property.Property, value);
        return this;
    }

    /// <summary>Converts to an untyped <see cref="Fact" />.</summary>
    public static implicit operator Fact(Fact<TFact> fact) => new(fact.Buffer);
}
