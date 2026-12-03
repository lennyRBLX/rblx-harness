-- HTB1. Console transport is hex of buffer bytes, never tostring(buffer).
local Codec = {}

local function token(value)
	assert(type(value) == "string" and #value > 0 and #value <= 96 and string.match(value, "^[%w_%.:/%-]+$"), "invalid identity")
	return value
end

local function integer(value)
	assert(type(value) == "number" and value >= 0 and value <= 9007199254740991 and value % 1 == 0, "invalid integer")
	return string.format("%.0f", value)
end

function Codec.reason(value)
	return string.sub(string.gsub(tostring(value), "[^ -~]", " "):gsub("|", "/"), 1, 160)
end

-- FNV-1a 32 over the source with each CRLF read as LF; src/source_digest.rs computes the same.
function Codec.digest(source)
	assert(type(source) == "string", "source must be a string")
	local text = (string.gsub(source, "\r\n", "\n"))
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
function Codec.instancePath(instance)
	local segments = {}
	local current = instance
	while current and current ~= game do
		local escaped = string.gsub(current.Name, ".", function(character)
			local byte = string.byte(character)
			if byte < 32 or byte > 126 or character == "%" or character == "/" or character == "|" then
				return string.format("%%%02X", byte)
			end
			return nil
		end)
		table.insert(segments, 1, escaped)
		current = current.Parent
	end
	return table.concat(segments, "/")
end

function Codec.encode(result)
	local rows = { "HTB1", table.concat({ "R", token(result.id), result.status, integer(result.passed), integer(result.failed), integer(result.skipped), result.reason or "-" }, "\t") }
	for _, metric in result.metrics do
		table.insert(rows, table.concat({ "M", token(metric.method), token(metric.workload), metric.kind,
			integer(metric.count), integer(metric.total), integer(metric.maximum), integer(metric.threshold),
			integer(metric.spikeCount), integer(metric.overflow), integer(metric.window) }, "\t"))
		for _, spike in metric.spikes do
			table.insert(rows, table.concat({ "P", metric.method, metric.workload, metric.kind, integer(spike[1]), integer(spike[2]) }, "\t"))
		end
	end
	for _, source in result.sources or {} do
		assert(#source.instance > 0 and #source.instance <= 400 and not string.find(source.instance, "[^ -{}~]"), "invalid source path")
		assert(string.match(source.digest, "^fnv1a32:%x+:%d+$"), "invalid source digest")
		table.insert(rows, table.concat({ "S", source.instance, source.digest }, "\t"))
	end
	local text = table.concat(rows, "\n") .. "\n"
	assert(#text <= 65536, "payload limit")
	return buffer.fromstring(text)
end

function Codec.records(side, name, run, payload)
	assert(side == "SERVER" or side == "CLIENT", "invalid side")
	token(name)
	token(run)
	local text = buffer.tostring(payload)
	assert(#text > 0 and #text <= 65536, "payload limit")
	local checked = side .. "|" .. name .. "|" .. run .. "\0" .. text
	local a, b = 1, 0
	for i = 1, #checked do
		a = (a + string.byte(checked, i)) % 65521
		b = (b + a) % 65521
	end
	local checksum = string.format("%08x", b * 65536 + a)
	local count = math.ceil(#text / 512)
	local records = {}
	for index = 1, count do
		local bytes = {}
		for offset = (index - 1) * 512, math.min(index * 512, #text) - 1 do
			table.insert(bytes, string.format("%02x", buffer.readu8(payload, offset)))
		end
		table.insert(records, table.concat({ side, name, "BUF", "1", run, tostring(index), tostring(count), tostring(#text), checksum, table.concat(bytes) }, "|"))
	end
	return records
end

return Codec
