-- Counts traffic per remote: sends, peak, mean and p95 payload bytes. An
-- unreliable send over the byte limit may be dropped, so the census flags it.
const UNRELIABLE_CLASS = "UnreliableRemoteEvent"
const UNRELIABLE_LIMIT = 900

export type Census = {
	limit: number,
	remotes: { [string]: Entry? },
}

export type Row = {
	Name: string,
	Unreliable: boolean,
	Count: number,
	Peak: number,
	Mean: number,
	P95: number,
	Over: number,
	Flagged: boolean,
}

type Entry = {
	unreliable: boolean,
	sizes: { number },
}

const m = {}

-- publics

-- A census that flags unreliable sends larger than `limit` bytes (default 900).
function m.new(limit: number?): Census
	const chosen = limit or UNRELIABLE_LIMIT
	if type(chosen) ~= "number" or chosen <= 0 then
		error("limit must be a positive number of bytes", 2)
	end

	return {
		limit = chosen,
		remotes = {},
	}
end

-- The payload size of a buffer or string in bytes.
function m.Size(payload: buffer | string): number
	if type(payload) == "buffer" then
		return buffer.len(payload)
	elseif type(payload) == "string" then
		return #payload
	end

	error("payload must be a buffer or string", 2)
end

-- Record one send. A remote Instance names itself and its reliability; pass
-- `unreliable` with a plain name.
function m.Record(
	census: Census,
	remote: Instance | string,
	bytes: number,
	unreliable: boolean?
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

	local entry = census.remotes[name]
	if not entry then
		entry = {
			unreliable = lossy,
			sizes = {},
		}
		census.remotes[name] = entry
	end

	table.insert(entry.sizes, bytes)
end

-- One row per remote, sorted by name.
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

		table.insert(rows, {
			Name = name,
			Unreliable = entry.unreliable,
			Count = #sorted,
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
