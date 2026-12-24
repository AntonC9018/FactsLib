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
            NullabilityState.Nullable => true,
            NullabilityState.NotNull => false,
            _ => null,
        };
    }
}
