-- Times events between the server and its clients on the shared server clock.
-- The sender stamps a payload or attribute, the receiver observes the stamp,
-- and Summary reports the latency in milliseconds.
const Workspace = game:GetService("Workspace")

export type Summary = {
	Count: number,
	Mean: number,
	P50: number,
	P95: number,
	Max: number,
}

export type Timing = {
	clock: () -> number,
	samples: { [string]: { number }? },
}

const m = {}

-- privates

local function serverTime(): number
	const ok, now = pcall(Workspace.GetServerTimeNow, Workspace)
	assert(ok, "server clock unavailable")
	return now
end

local function percentile(sorted: { number }, share: number): number
	return sorted[math.max(1, math.ceil(#sorted * share))]
end

-- publics

-- A timing log. `clock` replaces the server clock in tests.
function m.new(clock: (() -> number)?): Timing
	return {
		clock = clock or serverTime,
		samples = {},
	}
end

-- The shared clock now, in seconds; send it with the event.
function m.Stamp(timing: Timing): number
	return timing.clock()
end

-- Record the latency of `label` from a received stamp and return it in
-- seconds. A negative latency means the clocks have not converged yet.
function m.Observe(timing: Timing, label: string, sentAt: number, receivedAt: number?): number
	if type(sentAt) ~= "number" then
		error("sentAt must be a stamp", 2)
	end

	const latency = (receivedAt or timing.clock()) - sentAt
	const samples = timing.samples[label] or {}
	timing.samples[label] = samples
	table.insert(samples, latency)
	return latency
end

-- Stamp attribute `label` on a replicated instance for the other side.
-- Returns false when the attribute cannot be set.
function m.Publish(timing: Timing, instance: Instance, label: string): boolean
	return (pcall(instance.SetAttribute, instance, label, timing.clock()))
end

-- Observe each stamp the other side publishes on `instance` under `label`.
-- The caller owns the connection.
function m.Watch(timing: Timing, instance: Instance, label: string): RBXScriptConnection
	return instance:GetAttributeChangedSignal(label):Connect(function()
		const sentAt = instance:GetAttribute(label)
		if type(sentAt) == "number" then
			m.Observe(timing, label, sentAt)
		end
	end)
end

-- Count, mean, median, p95 and max latency of `label` in milliseconds.
function m.Summary(timing: Timing, label: string): Summary?
	const samples = timing.samples[label]
	if not samples then
		return nil
	end

	const sorted = table.clone(samples)
	table.sort(sorted)
	local total = 0
	for _, latency in sorted do
		total += latency
	end

	return {
		Count = #sorted,
		Mean = total / #sorted * 1000,
		P50 = percentile(sorted, 0.5) * 1000,
		P95 = percentile(sorted, 0.95) * 1000,
		Max = sorted[#sorted] * 1000,
	}
end

-- Check with a Runner context that the p95 latency of `label` is at most
-- `limitMs`; a label without samples fails.
function m.Check(timing: Timing, context: any, label: string, limitMs: number): ()
	const summary = m.Summary(timing, label)
	context:check(summary and summary.P95 <= limitMs, function()
		if not summary then
			return `{label}: no samples`
		end

		return string.format("%s p95 %.3f ms limit %.3f ms", label, summary.P95, limitMs)
	end, label)
end

return m
