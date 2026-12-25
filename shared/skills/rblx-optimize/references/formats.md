# Compact formats

Compare through the consuming path. Preserve precision, inspection, recovery and migration. Consider compact formats for large machine-processed data and readable fields for PlayerData people inspect. Follow the [codec rules](../../rblx-writer/references/network.md).

| Candidate | Required comparison/contract |
|---|---|
| Fixed widths | Set range, signedness, offsets, byte order and overflow policy. Count headers and padding. Use fixed widths for random access or independent updates. |
| Dictionary IDs | Use for low cardinality. Include dictionary bytes, lifetime, updates and decode cost. Keep a reversible mapping. |
| Bit packing | Use for narrow ranges. Check masks, cross-byte access and bounds. Compare block widths or exceptions when outliers inflate width. |
| Varints and ZigZag | Use for mostly small magnitudes. Use ZigZag for signed values. Check large values against fixed-width sizes and bound decoding. |
| Quantization | Set range, step, rounding, overflow and error bounds. Nearest rounding gives ≤ half a step within range, excluding floating-point error. 1/16 stud in an `i16` covers about 2,047 studs each way, and an angle fits a `u8` in 1.4 degree steps. Test boundary values and consumers. Recheck encodings when scale or range changes. |
| Deltas | Set the base, resets and dependency bounds. Require exact arithmetic without overflow for lossless coding. Check encoded widths, prefix reconstruction, checkpoint bytes and effects on neighbors or the suffix. Check propagated error for quantized chains. |
| Compression | Measure encode/decode, scratch, copies, headers, checkpoints and access or update cost. Include dictionary distribution and version costs and test held-out data. Keep data packed when consumers can use it. Check small and already compressed inputs. |

For persisted changes, require versioned bounded decoding, recovery, proportional migration, old/new fixtures and declared error checks before stored-data changes.

## Luau buffer defaults

- Fixed layout: pack the fields into one word with `bit32` shifts, write it once with a typed accessor, read it once and split it with `bit32.extract`. One `buffer.writebits` call per field costs 4 to 10 times as much, and at least 25 times as much in native code (OPT21). On a cold path, write whichever is clearer.
- A packed word and `buffer.readbits`/`writebits` share one bit layout, lowest bit first, so each reads what the other wrote. `bit32.replace` masks a field for you. `bit32.bor` with `bit32.lshift` does not. Prefer `bit32` to arithmetic packing.
- Widths known only at run time: use `buffer.writebits` and `readbits`. A hand-written bit accumulator is twice as slow.
- Whole-byte fields: use the typed accessor and leave them unpacked. In interpreted hot code, combine neighboring byte writes into one wider write. Native code gains nothing.
- Storage: arrays in tables read faster in interpreted code. Use a buffer for memory, garbage collection, wire size or native server code. A table takes 16 bytes per number, and a buffer takes 1, 2, 4 or 8. Move bytes in bulk with `buffer.copy`, `buffer.fill` and `buffer.writestring`.
- Flags save size, never time. Pack them for thousands of entities or for data you store or send. Keep named booleans on ordinary objects.

Mechanism sources: [quantization](https://github.com/KhronosGroup/glTF/blob/main/extensions/2.0/Khronos/KHR_mesh_quantization/README.md), [integer/delta packing](https://arxiv.org/abs/1209.2137), [varints/ZigZag](https://protobuf.dev/programming-guides/encoding/), [compression dictionaries](https://github.com/facebook/zstd#the-case-for-small-data-compression). Native/SIMD results do not predict Luau timing. For platform effects, use [engine-costs.md](engine-costs.md).
