namespace FactsLib.Tests;

internal sealed class TempFolder : IDisposable
{
    public string Root { get; }

    public TempFolder()
    {
        string folderName = $"factslib-guide-{Guid.NewGuid():N}";
        Root = Path.Combine(Path.GetTempPath(), folderName);
        Directory.CreateDirectory(Root);
    }

    public string PathOf(string relativeName) => Path.Combine(Root, relativeName);

    public string CreateSubfolder(string name)
    {
        string dir = Path.Combine(Root, name);
        Directory.CreateDirectory(dir);
        return dir;
    }

    public string WriteFile(string directory, string name, ReadOnlySpan<byte> contents)
    {
        string path = Path.Combine(directory, name);
        File.WriteAllBytes(path, contents);
        return path;
    }

    public void Dispose()
    {
        try
        {
            if (Directory.Exists(Root))
            {
                Directory.Delete(Root, recursive: true);
            }
        }
        catch (IOException)
        {
        }
    }
}
