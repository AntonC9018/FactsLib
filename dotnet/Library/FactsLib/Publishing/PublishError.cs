namespace FactsLib;

/// <summary>Why a file could not be published or deleted.</summary>
public readonly record struct PublishError
{
    /// <summary>Makes an error.</summary>
    /// <param name="message">What happened, which cannot be empty.</param>
    /// <param name="osErrorCode">What the operating system reported, if anything.</param>
    public PublishError(string message, OptionalOsErrorCode osErrorCode)
    {
        ArgumentException.ThrowIfNullOrEmpty(message);
        Message = message;
        OsErrorCode = osErrorCode;
    }

    /// <summary>What happened.</summary>
    public string Message { get; }

    /// <summary>What the operating system reported, if anything.</summary>
    public OptionalOsErrorCode OsErrorCode { get; }

    /// <summary>Returns the message.</summary>
    public override string ToString() => Message;
}

/// <summary>A <see cref="PublishError" />, or nothing if there was no error.</summary>
public readonly record struct OptionalPublishError
{
    /// <summary>Has no message if there is no error.</summary>
    private readonly PublishError _value;

    private OptionalPublishError(PublishError value)
    {
        _value = value;
    }

    /// <summary>No error.</summary>
    public static OptionalPublishError Null => default;

    /// <summary>Whether there was an error.</summary>
    // The property is null in a default value.
    public bool HasValue => !string.IsNullOrEmpty(_value.Message);

    /// <summary>The error.</summary>
    /// <exception cref="InvalidOperationException">There is none.</exception>
    public PublishError ValueOrThrow
    {
        get
        {
            if (!HasValue)
            {
                throw new InvalidOperationException("There was no error.");
            }
            return _value;
        }
    }

    /// <summary>Returns the error if there is one.</summary>
    public bool TryGetValue(out PublishError error)
    {
        error = _value;
        return HasValue;
    }

    /// <summary>Returns the message, or an empty text if there is no error.</summary>
    public override string ToString() => _value.Message ?? string.Empty;

    /// <summary>Wraps an error.</summary>
    public static implicit operator OptionalPublishError(PublishError error) => new(error);

    /// <summary>Returns the error.</summary>
    /// <exception cref="InvalidOperationException">There is none.</exception>
    public static explicit operator PublishError(OptionalPublishError error) => error.ValueOrThrow;
}
