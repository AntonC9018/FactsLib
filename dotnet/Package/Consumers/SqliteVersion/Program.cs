using FactsLib;

var version = FactsSqlite.GetVersion();
Console.WriteLine($"The engine uses SQLite {version}");

var dbName = $"factslib-consumer-{Guid.NewGuid():N}.db";
var dbPath = Path.Combine(Path.GetTempPath(), dbName);
try
{
    var ct = CancellationToken.None;
    var facts = new FactsBuilder();
    var years = facts.PartitionKey<int>();
    facts.Kind<Greeting>();

    await using var engine = await facts.Open($"Data Source={dbPath}", ct);
    await engine.Migrate(ct);
    var options = new PartitionOptions
    {
        Mode = PartitionMode.OpenOrCreate,
    };
    await using var partition = await engine.OpenPartition(years, 2026, options, ct);

    using (var changes = partition.NewChangeSet())
    {
        var greeting = new Greeting(Id: "hi", Message: "hello from source generator");
        changes.Record(greeting);
        await changes.Save(ct);
    }

    var key = Greeting.NewKey("hi");
    var found = new List<string>();
    await using var greetings = partition.QueryCurrent<Greeting>(g => g.Id == key.Value, ct);
    await foreach (var row in greetings)
    {
        found.Add(row.Message.GetValue());
    }

    if (found.Count != 1)
    {
        throw new InvalidOperationException("Expected exactly one greeting.");
    }

    var message = found[0];
    if (message != "hello from source generator")
    {
        throw new InvalidOperationException("Unexpected greeting message.");
    }

    Console.WriteLine($"Round-tripped greeting: {message}");
}
finally
{
    if (File.Exists(dbPath))
    {
        File.Delete(dbPath);
    }
}

[FactKind]
internal sealed record Greeting([FactKey] string Id, string Message);
