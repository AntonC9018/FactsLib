namespace FactsLib;

/// <summary>Marks a class or struct as a fact kind so the source generator builds its shape.</summary>
[AttributeUsage(AttributeTargets.Class | AttributeTargets.Struct, Inherited = false)]
public sealed class FactKindAttribute : Attribute;

/// <summary>Marks a property or constructor parameter as part of a fact kind's key.</summary>
[AttributeUsage(AttributeTargets.Property | AttributeTargets.Parameter)]
public sealed class FactKeyAttribute : Attribute;
