using System.Collections;
using System.Reflection;
using System.Runtime.CompilerServices;

namespace FactsLib;

internal readonly record struct AccessibleMember(
    string Name,
    Type Type,
    bool IsSettable,
    PropertyInfo? Property,
    FieldInfo? Field)
{
    internal object? GetValue(object instance) =>
        Property is not null ? Property.GetValue(instance) : Field!.GetValue(instance);

    internal void SetValue(object instance, object? value)
    {
        if (Property is not null)
        {
            Property.SetValue(obj: instance, value: value);
        }
        else
        {
            Field!.SetValue(obj: instance, value: value);
        }
    }

    internal bool IsNullableReference(NullabilityInfoContext nullability)
    {
        if (Type.IsValueType)
        {
            return false;
        }
        var info = Property is not null
            ? nullability.Create(Property)
            : nullability.Create(Field!);
        if (info.ReadState == NullabilityState.Nullable)
        {
            return true;
        }
        return false;
    }
}

internal readonly record struct ConstructorMemberBinding(
    ParameterInfo Parameter,
    AccessibleMember Member);

/// <summary>A member stored as properties, and the constructor parameter that sets it, if any.</summary>
internal readonly record struct LayoutMember(AccessibleMember Member, ParameterInfo? Parameter)
{
    internal Type Type => Member.Type;

    internal bool IsNullable(NullabilityInfoContext nullability)
    {
        if (Type.IsValueType)
        {
            var isNullableValue = Nullable.GetUnderlyingType(Type) is not null;
            return isNullableValue;
        }
        if (Member.IsNullableReference(nullability))
        {
            return true;
        }
        if (Parameter is null)
        {
            return false;
        }
        var info = nullability.Create(Parameter);
        var isNullableParameter = info.ReadState == NullabilityState.Nullable;
        return isNullableParameter;
    }
}

/// <summary>
/// The members of a type that are stored as properties, in property order, and how to create an instance.
/// </summary>
/// <param name="Ctor">The constructor to call, or <c>null</c> to use the default value of a struct.</param>
/// <param name="Members">First the members set by the constructor, then the other settable ones.</param>
/// <param name="CtorArguments">For each constructor parameter, the index of its member.</param>
internal sealed record ObjectLayout(
    ConstructorInfo? Ctor,
    LayoutMember[] Members,
    int[] CtorArguments)
{
    internal static ObjectLayout Of(Type type)
    {
        var accessible = TypeMemberLayout.Collect(type);
        var ctor = TypeMemberLayout.SelectConstructor(type, accessible, out var bindings);
        var members = new List<LayoutMember>();
        var indexByName = new Dictionary<string, int>(StringComparer.Ordinal);
        var ctorArguments = new int[bindings.Length];
        for (var i = 0; i < bindings.Length; i++)
        {
            var (parameter, member) = bindings[i];
            if (indexByName.TryAdd(member.Name, members.Count))
            {
                members.Add(new LayoutMember(member, parameter));
            }
            ctorArguments[i] = indexByName[member.Name];
        }
        foreach (var member in accessible.Values)
        {
            if (member.IsSettable && !indexByName.ContainsKey(member.Name))
            {
                members.Add(new LayoutMember(member, Parameter: null));
            }
        }
        return new ObjectLayout(ctor, [.. members], ctorArguments);
    }
}

internal static class TypeMemberLayout
{
    internal static Dictionary<string, AccessibleMember> Collect(Type type)
    {
        var chain = new List<Type>();
        for (var current = type;
             current is not null && current != typeof(object) && current != typeof(ValueType);
             current = current.BaseType)
        {
            chain.Add(current);
        }
        chain.Reverse();

        var isRecord = IsRecordClass(type);
        var members = new Dictionary<string, AccessibleMember>(StringComparer.Ordinal);
        const BindingFlags flags = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.DeclaredOnly;
        foreach (var current in chain)
        {
            foreach (var prop in current.GetProperties(flags))
            {
                if (!prop.CanRead || prop.GetIndexParameters().Length > 0)
                {
                    continue;
                }
                var getter = prop.GetGetMethod(nonPublic: true);
                if (getter is null || !IsPublicOrInternal(getter))
                {
                    continue;
                }
                if (isRecord && prop.Name == "EqualityContract")
                {
                    continue;
                }
                var setter = prop.GetSetMethod(nonPublic: true);
                var isSettable = setter is not null && IsPublicOrInternal(setter);
                var isOverride = getter.GetBaseDefinition() != getter;
                if (isOverride && members.TryGetValue(prop.Name, out var existing))
                {
                    members[prop.Name] = new AccessibleMember(
                        existing.Name,
                        prop.PropertyType,
                        IsSettable: existing.IsSettable || isSettable,
                        Property: prop,
                        Field: null);
                    continue;
                }
                members[prop.Name] = new AccessibleMember(
                    prop.Name,
                    prop.PropertyType,
                    isSettable,
                    Property: prop,
                    Field: null);
            }

            foreach (var field in current.GetFields(flags))
            {
                if (!IsPublicOrInternal(field) || field.IsSpecialName)
                {
                    continue;
                }
                if (field.Name.StartsWith('<'))
                {
                    continue;
                }
                if (field.IsDefined(typeof(CompilerGeneratedAttribute), inherit: false))
                {
                    continue;
                }
                members[field.Name] = new AccessibleMember(
                    field.Name,
                    field.FieldType,
                    IsSettable: !field.IsInitOnly,
                    Property: null,
                    Field: field);
            }
        }

        return members;
    }

    internal static ConstructorInfo? SelectConstructor(
        Type type,
        Dictionary<string, AccessibleMember> members,
        out ConstructorMemberBinding[] bindings)
    {
        var isRecord = IsRecordClass(type);
        var ctors = type
            .GetConstructors(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance)
            .Where(IsConstructorAccessible)
            .OrderByDescending(static c => c.GetParameters().Length)
            .ToArray();

        ConstructorInfo? parameterless = null;
        foreach (var ctor in ctors)
        {
            var parameters = ctor.GetParameters();
            if (parameters.Length == 0)
            {
                parameterless = ctor;
                continue;
            }
            if (isRecord && parameters.Length == 1)
            {
                if (parameters[0].ParameterType == type)
                {
                    continue;
                }
            }
            var candidateBindings = new ConstructorMemberBinding[parameters.Length];
            var allMatch = true;
            for (var i = 0; i < parameters.Length; i++)
            {
                if (!TryMatchMember(parameters[i], members, out var matched))
                {
                    allMatch = false;
                    break;
                }
                candidateBindings[i] = new ConstructorMemberBinding(parameters[i], matched);
            }
            if (allMatch)
            {
                bindings = candidateBindings;
                return ctor;
            }
        }

        bindings = [];
        return parameterless;
    }

    private static bool TryMatchMember(
        ParameterInfo parameter,
        Dictionary<string, AccessibleMember> members,
        out AccessibleMember matched)
    {
        matched = default;
        if (parameter.Name is null || parameter.IsOut)
        {
            return false;
        }
        if (parameter.ParameterType.IsByRef)
        {
            if (!parameter.IsIn)
            {
                return false;
            }
            if (parameter.IsDefined(typeof(RequiresLocationAttribute), inherit: false))
            {
                return false;
            }
        }
        var paramType = parameter.ParameterType.IsByRef
            ? parameter.ParameterType.GetElementType()!
            : parameter.ParameterType;

        if (members.TryGetValue(parameter.Name, out var exact))
        {
            if (exact.Type == paramType)
            {
                matched = exact;
                return true;
            }
        }

        AccessibleMember? caseInsensitiveMatch = null;
        foreach (var candidate in members.Values)
        {
            if (!string.Equals(candidate.Name, parameter.Name, StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }
            if (candidate.Type != paramType)
            {
                continue;
            }
            if (caseInsensitiveMatch is not null)
            {
                return false;
            }
            caseInsensitiveMatch = candidate;
        }

        if (caseInsensitiveMatch is { } unique)
        {
            matched = unique;
            return true;
        }
        return false;
    }

    private static bool IsRecordClass(Type type)
    {
        if (type.IsValueType)
        {
            return false;
        }
        var eqContract = type.GetProperty(
            name: "EqualityContract",
            bindingAttr: BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance,
            binder: null,
            returnType: typeof(Type),
            types: Type.EmptyTypes,
            modifiers: null);
        if (eqContract is null)
        {
            return false;
        }
        var cloneMethod = type.GetMethod(
            name: "<Clone>$",
            bindingAttr: BindingFlags.Public | BindingFlags.Instance,
            binder: null,
            types: Type.EmptyTypes,
            modifiers: null);
        if (cloneMethod is not null)
        {
            return true;
        }
        return false;
    }

    private static bool IsConstructorAccessible(MethodBase method) =>
        method.IsPublic || method.IsAssembly || method.IsFamilyOrAssembly;

    private static bool IsPublicOrInternal(MethodBase method) =>
        method.IsPublic || method.IsAssembly;

    internal static bool IsNestedCompositeCandidate(Type type)
    {
        var nonNull = Nullable.GetUnderlyingType(type) ?? type;
        if (nonNull.IsPrimitive || nonNull.IsEnum || nonNull.IsArray)
        {
            return false;
        }
        if (nonNull.IsPointer || nonNull.IsByRef || nonNull.IsByRefLike)
        {
            return false;
        }
        if (nonNull.IsAbstract || nonNull.IsInterface || nonNull.ContainsGenericParameters)
        {
            return false;
        }
        if (PropertyCodec.Find(nonNull) is not null)
        {
            return false;
        }
        if (typeof(ITuple).IsAssignableFrom(nonNull) || typeof(IEnumerable).IsAssignableFrom(nonNull))
        {
            return false;
        }
        if (nonNull.Assembly == typeof(FactsEngine).Assembly)
        {
            return false;
        }
        if (nonNull.Namespace is "System" || nonNull.Namespace?.StartsWith("System.", StringComparison.Ordinal) == true)
        {
            return false;
        }
        if (nonNull.IsDefined(typeof(CompilerGeneratedAttribute), inherit: false))
        {
            return false;
        }
        return true;
    }

    private static bool IsPublicOrInternal(FieldInfo field) =>
        field.IsPublic || field.IsAssembly;
}
