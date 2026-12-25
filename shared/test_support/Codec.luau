-- Encodes HTB2 results and frames them for Studio output.
const CHUNK_BYTES = 8192
const FAILURE_LIMIT = 32
const CASE_LIMIT = 64

const m = {}

-- privates

local function token(value)
	const valid = type(value) == "string"
		and #value > 0
		and #value <= 96
		and string.match(value, "^[%w_%.:/%-]+$")
	assert(valid, "invalid identity")
	return value
end

local function integer(value)
	const valid = type(value) == "number"
		and value >= 0
		and value <= 9007199254740991
		and value % 1 == 0
	assert(valid, "invalid integer")
	return string.format("%.0f", value)
end

-- One decimal, or `-` for a rate the run could not read.
local function rate(value)
	if value == nil then
		return "-"
	end

	assert(value >= 0 and value < 1000000, "invalid rate")
	return string.format("%.1f", value)
end

-- How Studio compiled a source: `o` with its `--!optimize` level or `-`, then
-- `n` under `--!native`.
local function compiled(source)
	const level = if source.optimize then integer(source.optimize) else "-"
	return "o" .. level .. (if source.native then "n" else "")
end

function m.reason(value)
	local text = string.match(tostring(value), "^[^\r\n]*")
	text = string.gsub(text, "^[%a_][^:]*:%d+: ", "", 1)
	text = string.gsub(text, "%c", " "):gsub("|", "/")
	if not utf8.len(text) then
		text = string.gsub(text, "[^ -~]", " ")
	else
		text = string.gsub(text, "\194[\128-\159]", " ")
	end

	const cut = if #text > 160 then utf8.offset(text, 0, 161) - 1 else #text
	return string.sub(text, 1, cut)
end

-- FNV-1a 32 over the source with each CRLF read as LF;
-- src/source_digest.rs computes the same.
function m.digest(source)
	assert(type(source) == "string", "source must be a string")
	const text = (string.gsub(source, "\r\n", "\n"))
	local hash = 2166136261
	for start = 1, #text, 1024 do
		for _, byte in { string.byte(text, start, math.min(start + 1023, #text)) } do
			hash = bit32.bxor(hash, byte)
			hash = (bit32.lshift(hash, 24) + hash * 403) % 4294967296
		end
	end
	return string.format("fnv1a32:%08x:%d", hash, #text)
end

-- Escaped `/`-joined instance path from the service down.
function m.instancePath(instance)
	const segments = {}
	local current = instance
	while current and current ~= game do
		const escaped = string.gsub(current.Name, ".", function(character)
			const byte = string.byte(character)
			if byte < 32 or byte > 126 or character == "%" or character == "/"
				or character == "|"
			then
				return string.format("%%%02X", byte)
			end

			return nil
		end)
		table.insert(segments, 1, escaped)
		current = current.Parent
	end
	return table.concat(segments, "/")
end

function m.encode(result)
	const rows = {
		"HTB2",
		table.concat({
			"R",
			token(result.id),
			result.status,
			integer(result.passed),
			integer(result.failed),
			integer(result.skipped),
			result.reason or "-",
		}, "\t"),
	}
	if result.status ~= "pass" and result.failures then
		for index = 1, math.min(#result.failures, FAILURE_LIMIT) do
			const failure = result.failures[index]
			table.insert(rows, table.concat({
				"F",
				token(failure.id),
				failure.reason,
				failure.name,
			}, "\t"))
		end
	end

	if result.text == "editor" then
		table.insert(rows, "T\teditor")
	end

	const cases = result.cases or {}
	assert(#cases <= CASE_LIMIT, "case limit")
	for _, case in cases do
		table.insert(rows, table.concat({
			"C",
			token(case.id),
			case.status,
			rate(case.frameRate),
			rate(case.worstRate),
			rate(case.physicsRate),
			rate(case.ping),
			rate(case.target),
			rate(case.tolerance),
			integer(case.passed),
			integer(case.failed),
		}, "\t"))
	end

	for _, metric in result.metrics do
		table.insert(rows, table.concat({
			"M",
			token(metric.method),
			token(metric.workload),
			metric.kind,
			integer(metric.count),
			integer(metric.total),
			integer(metric.maximum),
			integer(metric.threshold),
			integer(metric.spikeCount),
			integer(metric.overflow),
			integer(metric.window),
			if metric.operations then integer(metric.operations) else nil,
		}, "\t"))
		for _, spike in metric.spikes do
			table.insert(rows, table.concat({
				"P",
				metric.method,
				metric.workload,
				metric.kind,
				integer(spike[1]),
				integer(spike[2]),
			}, "\t"))
		end
	end

	const sources = table.clone(result.sources or {})
	table.sort(sources, function(a, b)
		return a.instance < b.instance
	end)
	local previous = ""
	for _, source in sources do
		const valid = #source.instance > 0
			and #source.instance <= 400
			and not string.find(source.instance, "[^ -{}~]")
		assert(valid, "invalid source path")
		assert(source.instance > previous, "duplicate source path")
		const digest = string.match(source.digest, "^fnv1a32:([%da-f]+:%d+)$")
		assert(digest, "invalid source digest")
		local prefix = 0
		while prefix < #previous
			and string.byte(previous, prefix + 1) == string.byte(source.instance, prefix + 1)
		do
			prefix += 1
		end
		const row = { "S", integer(prefix), string.sub(source.instance, prefix + 1), digest }
		if source.draft then
			table.insert(row, "draft")
		end
		-- A driver that does not read the directives leaves `native` nil.
		if source.native ~= nil then
			table.insert(row, compiled(source))
		end

		table.insert(rows, table.concat(row, "\t"))
		previous = source.instance
	end

	const text = table.concat(rows, "\n") .. "\n"
	assert(#text <= 65536, "payload limit")
	return buffer.fromstring(text)
end

function m.records(side, name, run, payload)
	assert(side == "SERVER" or side == "CLIENT", "invalid side")
	token(name)
	token(run)
	const text = buffer.tostring(payload)
	assert(#text > 0 and #text <= 65536, "payload limit")
	const checked = side .. "|" .. name .. "|" .. run .. "\0" .. text
	local a, b = 1, 0
	for i = 1, #checked do
		a = (a + string.byte(checked, i)) % 65521
		b = (b + a) % 65521
	end

	const checksum = string.format("%08x", b * 65536 + a)
	const plain = string.gsub(text, "\n", "|")
	const chunks = {}
	local start = 1
	while start <= #plain do
		local nextStart = math.min(start + CHUNK_BYTES, #plain + 1)
		while nextStart <= #plain and bit32.band(string.byte(plain, nextStart), 0xC0) == 0x80 do
			nextStart -= 1
		end
		table.insert(chunks, string.sub(plain, start, nextStart - 1))
		start = nextStart
	end

	const records = {}
	for index, chunk in chunks do
		table.insert(records, table.concat({
			side,
			name,
			"BUF",
			"2",
			run,
			tostring(index),
			tostring(#chunks),
			tostring(#text),
			checksum,
			chunk,
			"END",
		}, "|"))
	end
	return records
end

return m
