using System.Collections.Concurrent;
using System.ComponentModel;
using System.Reflection;

namespace FactsLib.Generated;

/// <summary>
/// Which inputs of a rule may be <c>null</c>. Used only by generated code, which sees that in the source. Compiled
/// code does not always say it.
/// </summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class InputsShape<TInputs> where TInputs : notnull
{
    private static readonly ConcurrentDictionary<string, bool> MayBeNullByName = new(StringComparer.Ordinal);

    /// <summary>Registers the names of the inputs of which it is known.</summary>
    public static void Register(string[] optional, string[] required)
    {
        ArgumentNullException.ThrowIfNull(optional);
        ArgumentNullException.ThrowIfNull(required);
        foreach (var name in optional)
        {
            MayBeNullByName[name] = true;
        }
        foreach (var name in required)
        {
            MayBeNullByName[name] = false;
        }
    }

    /// <summary>Returns null if it is unknown.</summary>
    internal static bool? MayBeNull(MemberInfo input)
    {
        if (MayBeNullByName.TryGetValue(input.Name, out var mayBeNull))
        {
            return mayBeNull;
        }
        var context = new NullabilityInfoContext();
        var info = input is PropertyInfo property
            ? context.Create(property)
            : context.Create((FieldInfo) input);
        return info.ReadState switch
        {
            NullabilityState.Nullable when IsOfUnknownParameter(input) => null,
            NullabilityState.Nullable => true,
            NullabilityState.NotNull => false,
            _ => null,
        };
    }

    /// <summary>
    /// Whether the type of the input is a type parameter that allows nullable types. .NET then reads <c>T</c> like
    /// <c>T?</c>.
    /// </summary>
    private static bool IsOfUnknownParameter(MemberInfo input)
    {
        if (input.DeclaringType is not { IsGenericType: true } declaring)
        {
            return false;
        }
        var definition = declaring.GetGenericTypeDefinition()
            .GetMemberWithSameMetadataDefinitionAs(input);
        var type = definition is PropertyInfo property
            ? property.PropertyType
            : ((FieldInfo) definition).FieldType;
        const byte notNull = 1;
        if (type.IsGenericParameter && FindNullability(type) != notNull)
        {
            return true;
        }
        return false;
    }

    /// <summary>Reads what the compiler saved about a type parameter, or about all in the types around it.</summary>
    private static byte? FindNullability(Type parameter)
    {
        if (FindFlag(parameter, "System.Runtime.CompilerServices.NullableAttribute") is { } own)
        {
            return own;
        }
        for (var type = parameter.DeclaringType; type is not null; type = type.DeclaringType)
        {
            if (FindFlag(type, "System.Runtime.CompilerServices.NullableContextAttribute") is { } context)
            {
                return context;
            }
        }
        return null;
    }

    private static byte? FindFlag(Type type, string attributeName)
    {
        return type.GetCustomAttributesData()
            .Where(attribute => attribute.AttributeType.FullName == attributeName)
            .Select(static attribute => attribute.ConstructorArguments[0].Value as byte?)
            .FirstOrDefault();
    }
}
