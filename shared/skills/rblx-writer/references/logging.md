# Logging

- Log what helps someone act. Each line answers one question.
- Print the result, not the inputs: the delta, ratio or verdict.
- Show each value with its limit.
- Lead with a fixed message and stable ID; put changing values after.
- Say each fact once.
- Round to what the decision needs.
- Print values, not tables or Instances (WRIT65).
- For many rows, give one header, then values.
- Leave out hashes, dates, times, builds and paths. Keep them once in run artifacts.
- Use `print` for results, `warn` for a problem worth acting on that lets work go on, `error` when work must stop.
- Build a log string only when it will print. Keep logs out of hot paths and timed code.
- Sum per-frame data into count, mean, max and spikes.
- Send bulk data through a data channel, not the console.
- Logs drop old lines. Keep each result whole and collect it soon.
- Keep secrets and personal data out. Any player can read client output.
- In live play, log only actionable errors and warnings.
- Remove temporary diagnostics once the cause is known.
