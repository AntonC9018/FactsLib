namespace FactsLib.Tests;

internal sealed class TempFolder : IDisposable
{
    /// <summary>Where tests put their files. On Linux this is in memory, so that they do not wait for the disk.</summary>
    public static string TempRoot { get; } = Directory.Exists("/dev/shm") ? "/dev/shm" : Path.GetTempPath();

    public string Root { get; }

    public TempFolder()
    {
        string folderName = $"factslib-guide-{Guid.NewGuid():N}";
        Root = Path.Combine(TempRoot, folderName);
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
