# HTB1 protocol

Use shared TestSupport/collector; do not reimplement this codec for a test.

## Transport

Call `RunService:IsServer()` once: true → SERVER, false → CLIENT. LocalScripts and their ModuleScripts use CLIENT. Every record/notice starts `SIDE|TEST_SCRIPT_NAME|`.

`SIDE|NAME|BUF|1|RUN|SEQUENCE|COUNT|BYTES|ADLER32|HEX`

- Encode actual buffer bytes as lowercase hex, not the buffer object.
- Chunks: 512 bytes except final; one-based sequence; count = ceil(bytes/512). Limits: 65,536 payload bytes, 128 chunks/record, 64 collected runs.
- Adler-32 covers ASCII `SIDE|NAME|RUN`, zero byte, full payload; damage detection, not authentication.
- Require expected side/script/run and all chunks; order may vary. Identical chunk IDs/bytes are duplicate delivery; equal observations remain distinct. Reject conflicting metadata/bytes, unsupported versions, invalid lengths, checksums, rows or runtime prefixes.

## Payload

ASCII, LF-terminated, starts `HTB1\n`; TAB-separated fields, ordered rows:

```text
R ID STATUS PASSED FAILED SKIPPED REASON
M METHOD WORKLOAD KIND COUNT TOTAL_US MAX_US THRESHOLD_US SPIKES OVERFLOW WINDOW_US
P METHOD WORKLOAD KIND INDEX DURATION_US
S INSTANCE DIGEST
```

Each P follows its M. Identifiers: 1–96 letters/digits/underscore/dot/colon/slash/ hyphen. Status: pass/fail/cancelled/timeout/unrun. Pass requires assertions and no failures; other statuses require reason. Reason: ≤160 printable ASCII, no pipe; `-` is absent.

≤32 metrics; kinds: script/scheduling/setup/teardown. Durations: nearest integer microsecond; integers: 0..2^53−1. Missing observations omit M, never imply zero. Positive thresholds are fixed before execution; spike means strictly greater. One-based P observation indices; ≤256 stored spikes, stored + overflow = SPIKES. Reject trailing rows/fields, nonfinite values, unsupported kinds and duplicate metrics.

S records one spec or subject source: INSTANCE is the `/`-joined path from the service down, with `%`, `/`, `|` and non-printable bytes as `%XX`, ≤400 characters; DIGEST is `Codec.digest` of its Source (`fnv1a32:HEX8:LENGTH`, CRLF read as LF). ≤128 unique S rows.

## Display

Average first (total/count, ms to three decimals), spikes second. Keep metadata once in artifacts; omit dates, clocks, builds, ticks, per-case success and raw buffers. Preserve concise failure/control notices and relevant errors outside marker filters. New drivers emit HTB1 transport. For its structured results use the [saved-log procedure](procedure.md#collect-and-finish). Read historical `TEST|` JSON with `harness profile results <log> --historical`. For native profiler exports use the [performance evidence guide](../../rblx-optimize/references/measurement.md).
