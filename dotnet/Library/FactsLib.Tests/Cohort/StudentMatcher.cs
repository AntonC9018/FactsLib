using System.Globalization;
using System.Text;

namespace FactsLib.Tests.Cohort;

/// <summary>Finds the student whom a page belongs to by what is printed on it.</summary>
internal sealed class StudentMatcher
{
    private readonly Student[] _students;

    internal StudentMatcher(IEnumerable<Student> students)
    {
        _students = [.. students];
    }

    /// <summary>Returns null if nobody or more than one student fits.</summary>
    internal int? FindByName(string name)
    {
        var words = WordsOf(name);
        return Single(student => words.IsSubsetOf(WordsOf(student.Name)));
    }

    /// <summary>The title is only for names in Russian, since the list has them only in Romanian.</summary>
    internal int? Find(PageText page)
    {
        if (page.Name is null)
        {
            return null;
        }
        int? byName = FindByName(page.Name);
        if (byName is not null)
        {
            return byName;
        }
        int? byTitle = Single(student => student.TitleRu == page.Title);
        return byTitle;
    }

    private int? Single(Func<Student, bool> fits)
    {
        int? found = null;
        foreach (var student in _students.Where(fits))
        {
            if (found is not null)
            {
                return null;
            }
            found = student.Id;
        }
        return found;
    }

    private static HashSet<string> WordsOf(string name)
    {
        var letters = name.Normalize(NormalizationForm.FormD)
            .Where(static c => CharUnicodeInfo.GetUnicodeCategory(c) != UnicodeCategory.NonSpacingMark);
        return string.Concat(letters)
            .Split(' ', '-')
            .ToHashSet(StringComparer.OrdinalIgnoreCase);
    }
}
