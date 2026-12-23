namespace FactsLib.Tests;

public sealed class NativeCallTests
{
    [Fact]
    public void NativeCancelError_PreservesCancellationToken()
    {
        using var cts = new CancellationTokenSource();
        var error = new Native.NativeError();
        var ex = Assert.Throws<OperationCanceledException>(() =>
            Native.NativeCall.ThrowIfError(Native.FactsErrorCode.Cancelled, in error, cts.Token));
        Assert.Equal(expected: cts.Token, actual: ex.CancellationToken);
    }
}
