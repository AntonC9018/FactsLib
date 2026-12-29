using System.Linq.Expressions;

namespace FactsLib;

/// <summary>
/// Says which files are published to an output folder. It converts to the <see cref="OutputFolder" />, which publishes
/// them.
/// </summary>
public sealed class OutputFolderBuilder
{
    private readonly SchemaModel _schema;
    private readonly OutputFolder _folder;

    internal OutputFolderBuilder(SchemaModel schema, OutputFolder folder)
    {
        _schema = schema;
        _folder = folder;
    }

    /// <summary>Adds the file that a property of the facts of <paramref name="kind" /> has.</summary>
    /// <param name="kind">The kind of the facts.</param>
    /// <param name="file">Names the property, such as <c>p => p.Zip</c>.</param>
    public void Add<TFact>(FactKind<TFact> kind, Expression<Func<TFact, FactFile?>> file) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(file);
        var schema = _schema.RequireOwned(kind, nameof(kind));
        Add(schema, file);
    }

    /// <summary>Adds the file that a property has, such as <c>(Package p) => p.Zip</c>.</summary>
    public void Add<TFact>(Expression<Func<TFact, FactFile?>> file) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(file);
        var schema = _schema.RequireKindByType(typeof(TFact));
        Add(schema, file);
    }

    /// <summary>Adds the file that a property has.</summary>
    public void Add(PropertyId<FactFile> file) => Add(PropertySchema.Require(file.Property));

    /// <summary>Adds the file that a property has. A fact without one publishes nothing.</summary>
    public void Add(OptionalPropertyId<FactFile> file) => Add(PropertySchema.Require(file.Property));

    private void Add(KindSchema kind, LambdaExpression file)
    {
        if (!LambdaFilterCompiler.TryResolveProperty(file.Body, file.Parameters[0], kind, out var property))
        {
            var message = $"`{file}` must name a property of '{kind.Name}', to publish its file to '{_folder.Name}'.";
            throw new ArgumentException(message: message, paramName: nameof(file));
        }
        Add(property);
    }

    private void Add(PropertySchema property)
    {
        _schema.ThrowIfFrozen();
        _schema.EnsureKindOwned(property.Kind);
        if (_folder.Files.Contains(property))
        {
            var message = $"'{property.Name}' of '{property.Kind.Name}' is already published to '{_folder.Name}'.";
            throw new InvalidOperationException(message);
        }
        _folder.Files.Add(property);
    }

    /// <summary>Returns the declared folder.</summary>
    public static implicit operator OutputFolder(OutputFolderBuilder builder)
    {
        ArgumentNullException.ThrowIfNull(builder);
        return builder._folder;
    }
}
