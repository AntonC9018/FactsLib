namespace FactsLib.Tests.Cohort;

/// <summary>Decides whose the pages of one scan are.</summary>
internal static class PageAssignment
{
    /// <summary>
    /// A form without a name is of the student before it, unless they already have such a form. Then it is of the
    /// next one. A form whose name does not fit exactly one student is left out.
    /// </summary>
    internal static PageOwner[] Assign(PageText[] pages, StudentMatcher matcher)
    {
        var named = pages.Select(matcher.Find)
            .ToArray();
        var hasForm = new HashSet<(int Student, PageKind Kind)>();
        for (int i = 0; i < pages.Length; i++)
        {
            if (named[i] is { } student)
            {
                hasForm.Add((student, pages[i].Kind));
            }
        }

        var owners = new List<PageOwner>();
        int? previous = null;
        for (int i = 0; i < pages.Length; i++)
        {
            var page = pages[i];
            if (page.Kind == PageKind.Useless)
            {
                continue;
            }
            int? owner = named[i];
            if (page.Name is null)
            {
                int? next = named.Skip(i)
                    .FirstOrDefault(static student => student is not null);
                owner = Take(previous, page.Kind) ?? Take(next, page.Kind);
            }
            if (owner is { } found)
            {
                owners.Add(new PageOwner(page.Page, found));
                previous = found;
            }
        }
        return [.. owners];

        int? Take(int? student, PageKind kind)
        {
            if (student is { } id && hasForm.Add((id, kind)))
            {
                return id;
            }
            return null;
        }
    }
}
