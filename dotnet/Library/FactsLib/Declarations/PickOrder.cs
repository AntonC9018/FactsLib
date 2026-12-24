namespace FactsLib;

/// <summary>Which of several facts a lookup finds.</summary>
public enum PickOrder
{
    /// <summary>The one with the least value.</summary>
    Min,

    /// <summary>The one with the greatest value.</summary>
    Max,
}

internal static class PickOrders
{
    internal static PickOrder RequireDefined(this PickOrder order)
    {
        if (order is PickOrder.Min or PickOrder.Max)
        {
            return order;
        }
        throw new ArgumentOutOfRangeException(paramName: nameof(order), actualValue: order, message: null);
    }
}
