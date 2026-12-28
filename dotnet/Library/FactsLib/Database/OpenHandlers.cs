namespace FactsLib;

/// <summary>
/// What to do when a database cannot be used as it is. <see cref="FactsBuilder.Open(DatabaseOptions, OpenHandlers, CancellationToken)" />
/// calls a handler only if the database needs it.
/// </summary>
/// <remarks>If a handler throws, the database is closed and <c>Open</c> throws the same.</remarks>
public sealed class OpenHandlers
{
    /// <summary>
    /// The database was made with other declarations. The handler calls <see cref="MigrationNeed.Migrate" />, or
    /// <c>Open</c> fails. A new database does not need it.
    /// </summary>
    public required Func<MigrationNeed, CancellationToken, Task> OnMigrationNeeded { get; init; }

    /// <summary>
    /// The folder with the files of the database is missing, or belongs to another database. The handler calls
    /// <see cref="FilesFolderNeed.UseFolder" /> or <see cref="FilesFolderNeed.CreateFolder" />, or <c>Open</c> fails.
    /// </summary>
    public required Func<FilesFolderNeed, CancellationToken, Task> OnFilesFolderMissing { get; init; }
}

/// <summary>A database that must be migrated before it can be used.</summary>
public sealed class MigrationNeed
{
    private readonly FactsEngine _engine;

    internal MigrationNeed(FactsEngine engine)
    {
        _engine = engine;
    }

    /// <summary>Migrates the database to the declarations that it is opened with.</summary>
    /// <exception cref="MigrationRefusedException">The database cannot be migrated.</exception>
    public Task Migrate(CancellationToken ct) => _engine.Migrate(ct);
}

/// <summary>A database whose files are not where they should be.</summary>
public sealed class FilesFolderNeed
{
    private readonly FactsEngine _engine;

    internal FilesFolderNeed(FactsEngine engine, string folder)
    {
        _engine = engine;
        Folder = folder;
    }

    /// <summary>Where the files should be.</summary>
    public string Folder { get; }

    /// <summary>
    /// Uses the folder at <paramref name="path" />, which must be the one of this database. This is not saved, so set
    /// <see cref="DatabaseOptions.FilesFolder" /> from then on.
    /// </summary>
    public Task UseFolder(string path, CancellationToken ct) => _engine.UseFilesFolder(path, ct);

    /// <summary>
    /// Creates <see cref="Folder" /> without any files. The facts keep the files that they had, which are then
    /// missing. This fails if the folder has the files of another database.
    /// </summary>
    public Task CreateFolder(CancellationToken ct) => _engine.CreateFilesFolder(ct);
}
