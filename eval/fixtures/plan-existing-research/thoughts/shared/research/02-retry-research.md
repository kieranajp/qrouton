# Retry research

## Summary

The active service owns retry policy in `calculator.go`. `Refresh` is its only caller and already receives a context. Timeout support should pass that context to the unexported `retry`, preserve the existing attempt bound, and stop retries immediately when that context is done.

## Where is cancellation enforced?

Nowhere. The unexported `retry` function bounds attempts but accepts no context, so cancellation and deadlines cannot stop an in-flight retry sequence.

## Which retry behavior is already tested?

Success and exhaustion. Cancellation and deadline expiry are not covered.
