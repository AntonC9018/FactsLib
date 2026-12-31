namespace FactsLib;

/// <summary>Marks a class or struct as a fact kind so the source generator builds its shape.</summary>
[AttributeUsage(AttributeTargets.Class | AttributeTargets.Struct, Inherited = false)]
public sealed class FactKindAttribute : Attribute;

/// <summary>
/// Marks a method that returns whether a fact matches, such as
/// <c>static bool InFolder(Document document, string folder) => document.Folder == folder</c>. The source generator adds
/// an overload without the fact, which returns the filter for a query. The class must be partial.
/// </summary>
[AttributeUsage(AttributeTargets.Method, Inherited = false)]
public sealed class FilterAttribute : Attribute;

/// <summary>Marks a property or constructor parameter as part of a fact kind's key.</summary>
[AttributeUsage(AttributeTargets.Property | AttributeTargets.Parameter)]
public sealed class FactKeyAttribute : Attribute;
