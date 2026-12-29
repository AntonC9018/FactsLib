using System.Text.Json;
using System.Text.Json.Serialization;

namespace FactsLib.Tests.Cohort;

public enum PageKind
{
    TitlePage = 1,
    Aviz = 2,
    Formular = 3,
    Declaration = 4,
    Useless = 5,
}

public enum PageLanguage
{
    Ro = 1,
    Ru = 2,
}

public enum ThesisType
{
    An = 1,
    Licenta = 2,
    Master = 3,
}

public sealed record ThesisEntry(ThesisType Type, string? Student, string Group, string TitleRo, string TitleRu);

public sealed record ThesisPdfEntry(string File, string[] TitlePageNames, string Owner);

/// <summary>What is printed on a scanned page, and whose page it is.</summary>
public sealed record PageEntry(
    int Number,
    PageKind Kind,
    PageLanguage? Language,
    string? Name,
    string? Title,
    bool IsNoisy,
    string? Owner);

public sealed record ScanEntry(string File, PageEntry[] Pages);

public sealed record PageReference(string File, int Number);

public sealed record ExpectedPackage(
    string Student,
    string? ThesisPdf,
    PageReference[] TitlePageRo,
    PageReference[] TitlePageRu,
    PageReference[] Aviz,
    PageReference[] Formular,
    PageReference[] Declaration,
    string[] Missing);

/// <summary>The made-up cohort in <c>tests/fixtures</c>.</summary>
public sealed record MockCohort(
    ThesisEntry[] Theses,
    ThesisPdfEntry[] ThesisPdfs,
    ScanEntry[] Scans,
    ExpectedPackage[] Expected)
{
    internal static JsonSerializerOptions JsonOptions { get; } = new(JsonSerializerDefaults.Web)
    {
        Converters =
        {
            new JsonStringEnumConverter(JsonNamingPolicy.CamelCase),
        },
        RespectNullableAnnotations = true,
        RespectRequiredConstructorParameters = true,
    };

    internal static MockCohort Read()
    {
        var path = Path.Combine(AppContext.BaseDirectory, "mock-cohort.json");
        using var file = File.OpenRead(path);
        return JsonSerializer.Deserialize<MockCohort>(file, JsonOptions)!;
    }
}
