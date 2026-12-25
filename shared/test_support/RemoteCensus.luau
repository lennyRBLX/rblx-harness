-- Counts traffic per remote: sends, sends per second, and peak, mean and p95
-- payload bytes. An unreliable send over the byte limit may be dropped, so the
-- census flags it.
const UNRELIABLE_CLASS = "UnreliableRemoteEvent"
const UNRELIABLE_LIMIT = 900
const NUMBER_BYTES = 9

export type Census = {
	limit: number,
	clock: () -> number,
	remotes: { [string]: Entry? },
}

export type Row = {
	Name: string,
	Unreliable: boolean,
	Count: number,
	PerSecond: number?,
	Peak: number,
	Mean: number,
	P95: number,
	Over: number,
	Flagged: boolean,
}

type Entry = {
	unreliable: boolean,
	sizes: { number },
	first: number,
	last: number,
}

const m = {}

-- publics

-- A census that flags unreliable sends larger than `limit` bytes (default 900).
-- `clock` replaces os.clock in tests.
function m.new(limit: number?, clock: (() -> number)?): Census
	const chosen = limit or UNRELIABLE_LIMIT
	if type(chosen) ~= "number" or chosen <= 0 then
		error("limit must be a positive number of bytes", 2)
	end

	return {
		limit = chosen,
		clock = clock or os.clock,
		remotes = {},
	}
end

-- The payload size in bytes. A buffer or string is exact. A number or a flat
-- array of numbers is an estimate of 9 bytes per number, returned with the
-- label "estimate".
function m.Size(payload: buffer | string | number | { number }): (number, "estimate"?)
	if type(payload) == "buffer" then
		return buffer.len(payload), nil
	elseif type(payload) == "string" then
		return #payload, nil
	end

	const numbers = if type(payload) == "table" then payload else { payload }
	local flat = payload ~= nil
	local count = 0
	for _, value in numbers do
		flat = flat and type(value) == "number"
		count += 1
	end

	if not flat or count ~= #numbers then
		error("payload must be a buffer, string, number or flat array of numbers", 2)
	end

	return count * NUMBER_BYTES, "estimate"
end

-- Record one send. A remote Instance names itself and its reliability; pass
-- `unreliable` with a plain name. The "estimate" label from Size may follow
-- the bytes and changes nothing.
function m.Record(
	census: Census,
	remote: Instance | string,
	bytes: number,
	unreliable: (boolean | "estimate")?
): ()
	if type(bytes) ~= "number" or bytes < 0 or bytes % 1 ~= 0 then
		error("bytes must be a whole number", 2)
	end

	local name = remote
	local lossy = unreliable == true
	if typeof(remote) == "Instance" then
		name = remote:GetFullName()
		lossy = remote.ClassName == UNRELIABLE_CLASS
	end

	const now = census.clock()
	local entry = census.remotes[name]
	if not entry then
		entry = {
			unreliable = lossy,
			sizes = {},
			first = now,
			last = now,
		}
		census.remotes[name] = entry
	end

	entry.last = now
	table.insert(entry.sizes, bytes)
end

-- One row per remote, sorted by name. `PerSecond` is the rate from the first
-- send to the last, or nil when the sends span no time.
function m.Report(census: Census): { Row }
	const rows = {}
	for name, entry in census.remotes do
		const sorted = table.clone(entry.sizes)
		table.sort(sorted)
		local total = 0
		local over = 0
		for _, size in sorted do
			total += size
			if entry.unreliable and size > census.limit then
				over += 1
			end
		end

		const span = entry.last - entry.first
		table.insert(rows, {
			Name = name,
			Unreliable = entry.unreliable,
			Count = #sorted,
			PerSecond = if span > 0 then (#sorted - 1) / span else nil,
			Peak = sorted[#sorted],
			Mean = total / #sorted,
			P95 = sorted[math.max(1, math.ceil(#sorted * 0.95))],
			Over = over,
			Flagged = over > 0,
		})
	end

	table.sort(rows, function(a, b)
		return a.Name < b.Name
	end)
	return rows
end

-- Check each remote with a Runner context: a flagged remote fails.
function m.Check(census: Census, context: any): ()
	for _, row in m.Report(census) do
		context:check(not row.Flagged, function()
			return `{row.Name}: {row.Over} unreliable sends over {census.limit} B`
		end, "census")
	end
end

return m
