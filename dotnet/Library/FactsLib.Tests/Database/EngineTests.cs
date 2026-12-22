using System.Reflection;
using System.Runtime.InteropServices;
using System.Runtime.Loader;
using FactsLib.Native;

namespace FactsLib.Tests;

public sealed class EngineTests
{
    [Fact]
    public void SecondCopyOfTheEngineIsNoticed()
    {
        // An assembly can have only one resolver, so this uses a copy of FactsLib of its own.
        var context = new AssemblyLoadContext(name: null);
        var assembly = context.LoadFromAssemblyPath(typeof(FactsSqlite).Assembly.Location);
        var secondEngine = NativeLibrary.Load(CopyEngine());
        NativeLibrary.SetDllImportResolver(
            assembly,
            (name, _, _) => name == NativeMethods.Library ? secondEngine : 0);

        var getVersion = assembly
            .GetType(typeof(FactsSqlite).FullName!)!
            .GetMethod(nameof(FactsSqlite.GetVersion))!;
        Assert.Throws<InvalidOperationException>(() => getVersion.Invoke(
            obj: null,
            invokeAttr: BindingFlags.DoNotWrapExceptions,
            binder: null,
            parameters: null,
            culture: null));
    }

    private static string CopyEngine()
    {
        var name = OperatingSystem.IsWindows() ? "facts.dll" : "libfacts.so";
        var folder = Path.Combine(AppContext.BaseDirectory, "second-engine");
        Directory.CreateDirectory(folder);
        var copy = Path.Combine(folder, name);
        File.Copy(
            sourceFileName: Path.Combine(AppContext.BaseDirectory, name),
            destFileName: copy,
            overwrite: true);
        return copy;
    }
}
