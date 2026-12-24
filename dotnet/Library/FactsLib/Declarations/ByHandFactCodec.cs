using System.Reflection;
using FactsLib.Generated;

namespace FactsLib;

/// <summary>Reflection-based reader/writer for <see cref="FactsBuilder.AddKind{TFact}(string)" /> kinds.</summary>
internal sealed class ByHandFactCodec
{
    private readonly ObjectNode _root;
    private readonly IReadOnlyDictionary<string, ObjectNode> _nestedByPath;

    private ByHandFactCodec(ObjectNode root, IReadOnlyDictionary<string, ObjectNode> nestedByPath)
    {
        _root = root;
        _nestedByPath = nestedByPath;
    }

    internal static ByHandFactCodec Build(Type type, KindSchema kind)
    {
        var builder = new NodeBuilder(kind);
        var root = builder.BuildNode(type, prefix: string.Empty, parentOptional: false);
        builder.ThrowIfMissing(type);
        return new ByHandFactCodec(root, builder.NestedByPath);
    }

    internal void Write(object instance, IShapeTarget target) => WriteNode(_root, instance, target);

    internal object Read(RowLocation row) => ReadNode(_root, row);

    internal object ReadNested(RowLocation row, string path) => ReadNode(_nestedByPath[path], row);

    private static void WriteNode(ObjectNode node, object? instance, IShapeTarget target)
    {
        foreach (var member in node.Members)
        {
            var value = instance is null ? null : member.Accessible.GetValue(instance);
            if (member.Leaf is { } leaf)
            {
                target.SetValue(leaf.Property.Index, value);
            }
            else
            {
                WriteNode(member.Child!, value, target);
            }
        }
    }

    private static object ReadNode(ObjectNode node, RowLocation row)
    {
        var args = new object?[node.CtorArguments.Length];
        for (var i = 0; i < args.Length; i++)
        {
            args[i] = ReadMember(node.CtorArguments[i], row);
        }
        var instance = node.Ctor is null
            ? Activator.CreateInstance(node.Type)!
            : node.Ctor.Invoke(args);
        foreach (var member in node.Setters)
        {
            var value = ReadMember(member, row);
            member.Accessible.SetValue(instance: instance, value: value);
        }
        return instance;
    }

    private static object? ReadMember(MemberPlan member, RowLocation row)
    {
        if (member.Leaf is { } leaf)
        {
            var value = row.ReadBoxed(leaf.Property, leaf.Codec);
            if (value is null && leaf.IsRequiredWithinParent)
            {
                var message = $"Required property '{leaf.Property.Name}' is missing.";
                throw new EngineBugException(message);
            }
            return value;
        }
        var child = member.Child!;
        if (member.IsOptional && !IsAnyLeafPresent(child, row))
        {
            return null;
        }
        return ReadNode(child, row);
    }

    private static bool IsAnyLeafPresent(ObjectNode node, RowLocation row)
    {
        foreach (var member in node.Members)
        {
            if (member.Leaf is { } leaf && row.IsPresent(leaf.Property))
            {
                return true;
            }
            if (member.Child is not null && IsAnyLeafPresent(member.Child, row))
            {
                return true;
            }
        }
        return false;
    }

    /// <summary>Matches the members of a type to the declared properties of a kind.</summary>
    private sealed class NodeBuilder(KindSchema kind)
    {
        private readonly NullabilityInfoContext _nullability = new();
        private readonly NestingGuard _nesting = new();
        private readonly List<string> _missing = [];
        private readonly Dictionary<string, ObjectNode> _nestedByPath = new(StringComparer.Ordinal);

        internal IReadOnlyDictionary<string, ObjectNode> NestedByPath => _nestedByPath;

        internal ObjectNode BuildNode(Type type, string prefix, bool parentOptional)
        {
            _nesting.Enter(type);
            var layout = ObjectLayout.Of(type);
            if (layout.Ctor is null && !type.IsValueType)
            {
                var message = $"Type '{type.FullName}' has no suitable public or internal constructor for AddKind.";
                throw new InvalidOperationException(message);
            }

            var members = new MemberPlan[layout.Members.Length];
            for (var i = 0; i < members.Length; i++)
            {
                members[i] = BuildMember(layout.Members[i], prefix: prefix, parentOptional: parentOptional);
            }
            var ctorArguments = Array.ConvertAll(layout.CtorArguments, index => members[index]);
            var setters = members
                .Where((_, index) => layout.Members[index].Parameter is null)
                .ToArray();
            _nesting.Leave(type);
            return new ObjectNode(type, layout.Ctor, Members: members, CtorArguments: ctorArguments, Setters: setters);
        }

        internal void ThrowIfMissing(Type type)
        {
            if (_missing.Count > 0)
            {
                var names = string.Join(separator: ", ", values: _missing);
                var message = $"Kind '{kind.Name}' for type '{type.FullName}' is missing property declarations for: {names}.";
                throw new InvalidOperationException(message);
            }
        }

        private MemberPlan BuildMember(LayoutMember member, string prefix, bool parentOptional)
        {
            var path = prefix.Length == 0 ? member.Member.Name : $"{prefix}.{member.Member.Name}";
            var isMemberNullable = IsNullable(member);
            var isOptional = parentOptional || isMemberNullable;
            if (PropertyCodec.Find(member.Type) is { } codec)
            {
                var nonNullType = Nullable.GetUnderlyingType(member.Type) ?? member.Type;
                var property = FindProperty(path, nonNullType, codec, isOptional);
                return new MemberPlan(
                    member.Member,
                    isOptional,
                    new Leaf(property, codec, IsRequiredWithinParent: !isMemberNullable),
                    Child: null);
            }
            var type = Nullable.GetUnderlyingType(member.Type) ?? member.Type;
            if (!TypeMemberLayout.IsNestedCompositeCandidate(type))
            {
                var message = $"Member '{path}' on kind '{kind.Name}' has unsupported property type '{type.FullName}'.";
                throw new ArgumentException(message);
            }
            var child = BuildNode(type, prefix: path, parentOptional: isOptional);
            if (child.Members.Length == 0)
            {
                var message = $"Member '{path}' on kind '{kind.Name}' has nested type '{type.FullName}' with no supported properties.";
                throw new ArgumentException(message);
            }
            _nestedByPath.Add(path, child);
            return new MemberPlan(member.Member, isOptional, Leaf: null, child);
        }

        private bool IsNullable(LayoutMember member)
        {
            if (member.Type.IsValueType)
            {
                var isNullableValue = Nullable.GetUnderlyingType(member.Type) is not null;
                return isNullableValue;
            }
            if (member.Member.IsNullableReference(_nullability))
            {
                return true;
            }
            if (member.Parameter is null)
            {
                return false;
            }
            var nullability = _nullability.Create(member.Parameter);
            var isNullableParameter = nullability.ReadState == NullabilityState.Nullable;
            return isNullableParameter;
        }

        /// <summary>If the property is missing, the result must not be used: <see cref="ThrowIfMissing" /> will throw.</summary>
        private PropertySchema FindProperty(string path, Type nonNullType, PropertyCodec codec, bool isOptional)
        {
            if (!kind.TryGetProperty(path, out var declared))
            {
                _missing.Add(path);
                return declared;
            }
            if (declared.ClrType != nonNullType || declared.Descriptor != codec.Descriptor || declared.IsOptional != isOptional)
            {
                var message = $"Property '{path}' on kind '{kind.Name}' does not match CLR member: expected ({nonNullType.Name}, {codec.Descriptor.Type}, {codec.Descriptor.Keep}, optional={isOptional}), declared ({declared.ClrType.Name}, {declared.Descriptor.Type}, {declared.Descriptor.Keep}, optional={declared.IsOptional}).";
                throw new ArgumentException(message);
            }
            declared.IsClrMapped = true;
            return declared;
        }
    }

    private readonly record struct Leaf(PropertySchema Property, PropertyCodec Codec, bool IsRequiredWithinParent);

    private sealed record ObjectNode(
        Type Type,
        ConstructorInfo? Ctor,
        MemberPlan[] Members,
        MemberPlan[] CtorArguments,
        MemberPlan[] Setters);

    /// <summary>A member stored as one property, or as those of a nested object.</summary>
    private sealed record MemberPlan(
        AccessibleMember Accessible,
        bool IsOptional,
        Leaf? Leaf,
        ObjectNode? Child);
}
