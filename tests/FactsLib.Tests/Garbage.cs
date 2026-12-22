namespace FactsLib.Tests;

/// <summary>Runs the garbage collector for tests of what happens to forgotten objects.</summary>
internal static class Garbage
{
    /// <summary>Threads that worked on the object can refer to it for a moment longer.</summary>
    public static async Task WaitUntilCollected(WeakReference reference, CancellationToken ct)
    {
        var deadline = DateTime.UtcNow + TimeSpan.FromSeconds(30);
        while (reference.IsAlive)
        {
            Assert.True(DateTime.UtcNow < deadline, "Something still refers to the object.");
            await Collect(ct);
        }
    }

    public static async Task Collect(CancellationToken ct)
    {
        // Leaves the stack of the finished method, which still refers to its locals in a debug build.
        await Task.Delay(millisecondsDelay: 10, ct);
        GC.Collect();
        GC.WaitForPendingFinalizers();
    }
}
