-- Paged script reads: `start` indexes a scope into `shared.__HarnessRead[id]`, `index` and
-- `texts` return pages under `Request.budget` encoded bytes, and `clear` drops the slot. With
-- `Request.editor` the text is the one the script editor shows, an open draft or else the Source,
-- and a draft's index row ends with the digest of its stored source.
-- `digests` returns, without a slot, the digest of every script at each requested path, of the
-- editor's text when `Request.editor` is set.
local PLACE_SERVICES = {
	"Workspace", "Lighting", "MaterialService", "ReplicatedFirst", "ReplicatedStorage",
	"ServerScriptService", "ServerStorage", "StarterGui", "StarterPack", "StarterPlayer",
	"Teams", "SoundService", "Chat", "TextChatService", "LocalizationService", "TestService",
}
local SLOT_SECONDS = 900
local ScriptEditorService = game:GetService("ScriptEditorService")

local slots = shared.__HarnessRead or {}
shared.__HarnessRead = slots

local function slot()
	local current = slots[Request.id]
	assert(current, "studio-read-expired: the read slot is gone; read again")
	return current
end

if Request.op == "start" then
	local now = os.clock()
	for key, old in slots do
		if now - old.Created > SLOT_SECONDS then
			slots[key] = nil
		end
	end
	local roots = {}
	if #Request.roots == 0 then
		for _, name in PLACE_SERVICES do
			local service = game:FindFirstChildOfClass(name)
			if service then
				table.insert(roots, service)
			end
		end
	else
		for _, path in Request.roots do
			local root, cause = resolve(path)
			assert(root, "studio-read-root: " .. path .. " is " .. tostring(cause))
			table.insert(roots, root)
		end
	end
	local index, texts, seen = {}, {}, {}
	local bytes = 0
	local function add(instance: Instance)
		if seen[instance] or not SCRIPT_CLASSES[instance.ClassName] then
			return
		end
		seen[instance] = true
		local ok, source = pcall(function()
			return (instance :: any).Source
		end)
		if not ok or type(source) ~= "string" then
			return
		end
		local storedDigest = nil
		if Request.editor then
			local shown, text = pcall(ScriptEditorService.GetEditorSource, ScriptEditorService, instance)
			if shown and type(text) == "string" and text ~= source then
				storedDigest = digest(source)
				source = text
			end
		end
		local sourceDigest = digest(source)
		local runContext = nil
		if instance:IsA("BaseScript") then
			runContext = (instance :: BaseScript).RunContext.Name
		end
		table.insert(index, {
			path = instancePath(instance),
			class = instance.ClassName,
			runContext = runContext,
			digest = sourceDigest,
			utf8 = utf8.len(source) ~= nil,
			stored = storedDigest,
		})
		if not texts[sourceDigest] then
			texts[sourceDigest] = source
			bytes += #source
		end
	end
	for _, root in roots do
		add(root)
		local ok, descendants = pcall(root.GetDescendants, root)
		if ok then
			for _, descendant in descendants do
				add(descendant)
			end
		end
	end
	table.sort(index, function(a, b)
		if a.path ~= b.path then
			return a.path < b.path
		end
		return a.digest < b.digest
	end)
	slots[Request.id] = { Created = now, Index = index, Texts = texts, Wanted = {} }
	return reply(string.format('{"place_id":%d,"count":%d,"bytes":%d}', game.PlaceId, #index, bytes))
elseif Request.op == "index" then
	local index = slot().Index
	local rows = {}
	local used = 64
	local position = Request.offset + 1
	while position <= #index do
		local row = index[position]
		local encoded = "["
			.. quote(row.path) .. "," .. quote(row.class) .. ","
			.. (if row.runContext then quote(row.runContext) else "null") .. ","
			.. quote(row.digest) .. "," .. tostring(row.utf8) .. ","
			.. (if row.stored then quote(row.stored) else "null") .. "]"
		if used + #encoded + 1 > Request.budget then
			assert(#rows > 0, "studio-read-budget: one index row exceeds the page budget")
			break
		end
		table.insert(rows, encoded)
		used += #encoded + 1
		position += 1
	end
	local nextOffset = if position <= #index then tostring(position - 1) else "null"
	return reply('{"rows":[' .. table.concat(rows, ",") .. '],"next":' .. nextOffset .. "}")
elseif Request.op == "want" then
	local current = slot()
	for _, wanted in Request.digests do
		assert(current.Texts[wanted], "studio-read-unknown-digest: " .. wanted)
	end
	current.Wanted = Request.digests
	return reply(string.format('{"wanted":%d}', #current.Wanted))
elseif Request.op == "texts" then
	local current = slot()
	local items = {}
	local used = 64
	local position, offset = Request.cursor[1], Request.cursor[2]
	while position <= #current.Wanted do
		local key = current.Wanted[position]
		local text = current.Texts[key]
		local head = #key + 24
		local room = Request.budget - used - head
		if room < 64 then
			break
		end
		local size = math.min(#text - offset, room)
		local encoded = ""
		while true do
			while size > 0 and offset + size < #text
				and bit32.band(string.byte(text, offset + size + 1), 0xC0) == 0x80 do
				size -= 1
			end
			encoded = quote(string.sub(text, offset + 1, offset + size))
			if #encoded <= room then
				break
			end
			size = math.max(0, math.floor(size * room / #encoded) - 8)
		end
		if size == 0 and offset < #text then
			break
		end
		table.insert(items, "[" .. quote(key) .. "," .. tostring(offset) .. "," .. encoded .. "]")
		used += head + #encoded
		offset += size
		if offset >= #text then
			position += 1
			offset = 0
		end
	end
	assert(#items > 0 or position > #current.Wanted, "studio-read-budget: the page budget is too small")
	local cursor = if position <= #current.Wanted then string.format("[%d,%d]", position, offset) else "null"
	return reply('{"items":[' .. table.concat(items, ",") .. '],"next":' .. cursor .. "}")
elseif Request.op == "digests" then
	local rows = {}
	for _, path in Request.paths do
		local current = { game }
		for segment in string.gmatch(path, "[^/]+") do
			local name = string.gsub(segment, "%%(%x%x)", function(hex)
				return string.char(tonumber(hex, 16) :: number)
			end)
			local matches = {}
			for _, parent in current do
				for _, child in parent:GetChildren() do
					if child.Name == name then
						table.insert(matches, child)
					end
				end
			end
			current = matches
		end
		local digests = {}
		for _, instance in current do
			if instance ~= game and SCRIPT_CLASSES[instance.ClassName] then
				local ok, source = pcall(function()
					if Request.editor then
						return game:GetService("ScriptEditorService"):GetEditorSource(instance)
					end
					return (instance :: any).Source
				end)
				if ok and type(source) == "string" then
					table.insert(digests, quote(digest(source)))
				end
			end
		end
		table.insert(rows, "[" .. quote(path) .. ",[" .. table.concat(digests, ",") .. "]]")
	end
	return reply('{"paths":[' .. table.concat(rows, ",") .. "]}")
elseif Request.op == "clear" then
	slots[Request.id] = nil
	return reply('{"cleared":true}')
end
error("studio-read-op: unknown op " .. tostring(Request.op))
