# Codec and remote contracts

Keep existing Event/owner APIs. For engine-dependent limits, use [engine evidence](engine.md).

## Codecs

- Specify packet ID/version, widths, byte/bit order, units, length limits and trailing-byte policy. Decode fully before committing state.
- Require nonnegative integers for zero-based offsets and lengths. Check `offset + width` against `buffer.len(b)` for byte access and `buffer.len(b) * 8` for bit access. Match the typed buffer accessors' little-endian order when exchanging bytes, or convert to the external format's order. Bound strings, counts, allocations and loops. Grow writers from positive capacity to a fixed maximum; zero must not loop forever.
- Reject nonfinite or out-of-schema inputs, and fractions in exact integer fields. Integer writers wrap out-of-range values and drop fractions with no error, so round, then clamp, before writing (DATA38). Preserve UserIds with f64 or lossless mappings. Use strings for external integers beyond exact double range.
- Validate packed fields before combining them so excess bits cannot spill into adjacent fields. Store a signed bit field with a bias, or use `writei8`, `writei16` or `writei32`. A `bit32` shift of 32 or more gives 0, so a wider record uses two `u32` words. Bound varints by width and reject excess continuation and final overflow bits. Use a width that can hold the full ID range.
- Check boundary round trips, truncation, malformed lengths and overflow. Declare quantization error; preserve CFrame axes unless the schema permits loss. Use project IDs/names for durable enums.

## Transport

- Use `UnreliableRemoteEvent` only when the protocol tolerates loss and reordering. Restore full state when deltas depend on prior packets. Leave room for engine encoding under the current limit and test the largest real send in a playtest. The remote delivered 990 bytes and dropped 1,000. (Studio 0.750, 2026-12)
- Split state larger than one unreliable payload into numbered pieces. The receiver acknowledges the pieces it holds as a bitmask over a reliable remote. Resend only missing pieces after about twice the round-trip time, and go reliable after a fixed number of tries. Cap pieces in flight and per frame.
- Remotes share no order ([replication](replication.md)). Stamp every message kind of one stream against one sequence that the receiver compares in its own scope, and skip messages the applied state already includes. Sequence replaceable state updates the same way and discard stale ones.
- Set an interpolation delay from the measured age of the newest received sample plus a guard sized from observed minimum slack. Measure loss from the receiver's validated receipts. Send a streamed value from the callback that computed it, and pace sends by simulated time or physics steps. At 60 fps, a 50 ms timer on drawn frames drifts to 33 or 67 ms. (Studio 0.751, 2026-12)
- Bound batch counts/bytes and per-player queues; clear queues on leave.
- Use operation IDs and idempotent purchase/save handlers. Replace blocking InvokeClient dependencies with bounded requests, deadlines and disconnect cleanup.
- Validate runtime payloads despite typed wrappers; a generic remote name alone does not connect argument types to its schema.
- For HTTP, check protected-call success, HTTP status/Success and response schema separately. Protect JSON decoding; keep secrets server-side. Preserve the external contract for objects, arrays, nulls, mixed keys and large IDs; no invented sentinels.

DATA38/WRIT8 check literal codec risks and Event ownership; review computed schemas, protocol semantics and authorization separately.

Sources: [buffer](https://luau.org/library/#buffer-library), [remotes](https://create.roblox.com/docs/scripting/events/remote), [HTTP](https://create.roblox.com/docs/reference/engine/classes/HttpService).
