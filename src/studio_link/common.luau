-- Shared helpers for the harness Studio link; the Rust client prepends `RequestJson`.
local HttpService = game:GetService("HttpService")
local Request = HttpService:JSONDecode(RequestJson)

local SCRIPT_CLASSES = { Script = true, LocalScript = true, ModuleScript = true }

-- FNV-1a 32 over the source with each CRLF read as LF; src/source_digest.rs computes the same.
local function digest(source: string): string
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

local ESCAPES = { ['"'] = '\\"', ["\\"] = "\\\\", ["\n"] = "\\n", ["\r"] = "\\r", ["\t"] = "\\t" }

-- JSON string literal; bytes above 127 pass through, so callers send only valid UTF-8.
local function quote(text: string): string
	return '"' .. string.gsub(text, '[%c"\\]', function(character)
		return ESCAPES[character] or string.format("\\u%04x", string.byte(character))
	end) .. '"'
end

-- Escaped `/`-joined instance path from the service down, as Codec.instancePath writes it.
local function instancePath(instance: Instance): string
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

-- Resolves an escaped instance path; returns nil and a cause when it is missing or ambiguous.
local function resolve(path: string): (Instance?, string?)
	local current: Instance = game
	for segment in string.gmatch(path, "[^/]+") do
		local name = string.gsub(segment, "%%(%x%x)", function(hex)
			return string.char(tonumber(hex, 16) :: number)
		end)
		local match = nil
		for _, child in current:GetChildren() do
			if child.Name == name then
				if match then
					return nil, "ambiguous"
				end
				match = child
			end
		end
		if not match then
			return nil, "missing"
		end
		current = match
	end
	if current == game then
		return nil, "missing"
	end
	return current, nil
end

local function reply(json: string): string
	return "<<HR\n" .. json .. "\nHR>>"
end
