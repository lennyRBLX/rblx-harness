# Test buffer protocol

Use shared TestSupport/collector; do not reimplement this codec for a test.

## Transport

Call `RunService:IsServer()` once: true → SERVER, false → CLIENT. LocalScripts and their ModuleScripts use CLIENT. Every record/notice starts `SIDE|TEST_SCRIPT_NAME|`.

`SIDE|NAME|BUF|2|RUN|SEQUENCE|COUNT|BYTES|ADLER32|PLAIN|END`

- Replace payload LF with pipe. Preserve TAB, percent and spaces. Split at 8,192 bytes on UTF-8 boundaries. Each nonfinal chunk is 8,189–8,192 bytes. Sequences start at 1. Limits are 65,536 payload bytes and 64 collected runs.
- Saved v1 transport uses `BUF|1`, lowercase hex without `|END`, and 512-byte chunks except the final chunk. The collector still reads it.
- Adler-32 covers ASCII `SIDE|NAME|RUN`, zero byte, full payload; damage detection, not authentication.
- Require expected side/script/run and all chunks; order may vary. Identical chunk IDs/bytes are duplicate delivery; equal observations remain distinct. Reject conflicting metadata/bytes, unsupported versions, invalid lengths, checksums, rows or runtime prefixes.

## Payload

UTF-8 starts with `HTB2\n`. Fields use TAB and each row ends with LF.

```text
R ID STATUS PASSED FAILED SKIPPED REASON
F ID REASON
M METHOD WORKLOAD KIND COUNT TOTAL_US MAX_US THRESHOLD_US SPIKES OVERFLOW WINDOW_US
P METHOD WORKLOAD KIND INDEX DURATION_US
S PREFIX SUFFIX DIGEST
```

Each P follows its M. Identifiers use 1–96 ASCII letters, digits, underscores, dots, colons, slashes or hyphens. Status is pass/fail/cancelled/timeout/unrun. Pass requires assertions and zero failures. Other statuses require a reason. Reasons use up to 160 bytes of printable text without pipes. `-` marks an absent reason. HTB1 uses ASCII.

Runner keeps the first failure in R, counts all failures and includes F for up to the first 16. Use `context:check(condition, reason, id?)` or `context:within(id, actual, expected, limit)`. Pass a function as the reason to build it only when recorded. Passing results omit F.

≤32 metrics; kinds: script/scheduling/setup/teardown. Durations: nearest integer microsecond; integers: 0..2^53−1. Missing observations omit M, never imply zero. Positive thresholds are fixed before execution; spike means strictly greater. One-based P observation indices; ≤256 stored spikes, stored + overflow = SPIKES. Reject trailing rows/fields, nonfinite values, unsupported kinds and duplicate metrics.

S records up to 128 spec or subject sources sorted by escaped instance path. Start with an empty previous path. Keep PREFIX bytes from the previous path and append SUFFIX. Paths join names from the service down with `/`. Escape `%`, `/`, `|` and non-printable bytes as `%XX` within each name. Paths are at most 400 bytes. DIGEST is `HEX8:LENGTH` for FNV-1a 32 over Source with CRLF read as LF. HTB1 S rows instead carry the full path and `fnv1a32:HEX8:LENGTH`.

## Display

Average first (total/count, ms to three decimals), spikes second. Keep raw buffers out of display. Preserve concise failure/control notices and relevant errors outside marker filters. For structured results use the [saved-log procedure](procedure.md#collect-and-finish). Read historical `TEST|` JSON with `harness profile results <log> --historical`. For native profiler exports use the [performance evidence guide](../../rblx-optimize/references/measurement.md).

## Bulk artifacts

Write bytes with `require(TestSupport.Artifact).Write(driver, runId, value)`. Collect with [studio artifact](../../../../TOOLS.md#test-results-and-captures) before releasing the driver. Each run is immutable and lives under `Artifacts/<run>/<page>`.
