-- Language-server freshness: compares the text the script editor shows for each script, an open
-- draft or else its Source, with the copy the broker last acknowledged, kept in
-- `shared.__HarnessLsp[key]`, and returns added, changed and removed paths. The copies are
-- references to Studio's own strings, so nothing is duplicated or written out. A diff also lists
-- every draft with the digest of its stored source. Each reply lists the `not_utf8` scripts,
-- which stay closed, and the subtrees whose root has the attribute `HarnessBackup = true`, which
-- are skipped.
local ScriptEditorService = game:GetService("ScriptEditorService")

local PLACE_SERVICES = {
	"Workspace", "Lighting", "MaterialService", "ReplicatedFirst", "ReplicatedStorage",
	"ServerScriptService", "ServerStorage", "StarterGui", "StarterPack", "StarterPlayer",
	"Teams", "SoundService", "Chat", "TextChatService", "LocalizationService", "TestService",
}
local STATE_SECONDS = 3600

local states = shared.__HarnessLsp or {}
shared.__HarnessLsp = states

local function isBackup(instance: Instance): boolean
	local ok, value = pcall(instance.GetAttribute, instance, "HarnessBackup")
	return ok and value == true
end

type Place = {
	Sources: { [string]: string },
	-- Stored source of each script whose editor text differs from it.
	Drafts: { [string]: string },
	Ambiguous: { string },
	NotUtf8: { string },
	Backups: { string },
}

local function editorText(target: Instance, stored: string): string
	local ok, text = pcall(ScriptEditorService.GetEditorSource, ScriptEditorService, target :: any)
	return if ok and type(text) == "string" then text else stored
end

-- `known` holds the acknowledged texts, whose encoding needs no second check.
local function current(known: { [string]: string }): Place
	local place: Place = { Sources = {}, Drafts = {}, Ambiguous = {}, NotUtf8 = {}, Backups = {} }
	local sources, counts, broken = place.Sources, {}, {}
	local backupRoots = {}
	local function insideBackup(instance: Instance): boolean
		local node = instance.Parent
		while node and node ~= game do
			if backupRoots[node] then
				return true
			end
			node = node.Parent
		end
		return false
	end
	local function add(instance: Instance)
		if isBackup(instance) then
			backupRoots[instance] = true
			table.insert(place.Backups, instancePath(instance))
			return
		end
		if not SCRIPT_CLASSES[instance.ClassName] then
			return
		end
		if next(backupRoots) ~= nil and insideBackup(instance) then
			return
		end
		local ok, stored = pcall(function()
			return (instance :: any).Source
		end)
		if not ok or type(stored) ~= "string" then
			return
		end
		local path = instancePath(instance)
		counts[path] = (counts[path] or 0) + 1
		local text = editorText(instance, stored)
		if known[path] ~= text and not utf8.len(text) then
			broken[path] = true
			return
		end
		sources[path] = text
		place.Drafts[path] = if text ~= stored then stored else nil
	end
	for _, name in PLACE_SERVICES do
		local service = game:FindFirstChildOfClass(name)
		if service then
			local ok, descendants = pcall(service.GetDescendants, service)
			if ok then
				for _, descendant in descendants do
					add(descendant)
				end
			end
		end
	end
	for path, count in counts do
		if count > 1 then
			sources[path] = nil
			place.Drafts[path] = nil
			table.insert(place.Ambiguous, path)
		elseif broken[path] then
			table.insert(place.NotUtf8, path)
		end
	end
	table.sort(place.Ambiguous)
	table.sort(place.NotUtf8)
	table.sort(place.Backups)
	return place
end

local function list(paths: { string }): string
	local out = table.create(#paths)
	for index, path in paths do
		out[index] = quote(path)
	end
	return "[" .. table.concat(out, ",") .. "]"
end

-- `[path, stored digest]` rows of the drafts. `cache` keeps each digest while its source stays.
local function draftRows(drafts: { [string]: string }, cache: { [string]: { Source: string, Digest: string } }): string
	local rows = {}
	for path in cache do
		if drafts[path] == nil then
			cache[path] = nil
		end
	end
	for path, stored in drafts do
		local held = cache[path]
		if not held or held.Source ~= stored then
			held = { Source = stored, Digest = digest(stored) }
			cache[path] = held
		end
		table.insert(rows, "[" .. quote(path) .. "," .. quote(held.Digest) .. "]")
	end
	table.sort(rows)
	return "[" .. table.concat(rows, ",") .. "]"
end

if Request.op == "diff" then
	local now = os.clock()
	for key, old in states do
		if key ~= Request.key and now - old.Touched > STATE_SECONDS then
			states[key] = nil
		end
	end
	local state = states[Request.key]
	if not state then
		if not Request.reset then
			return reply('{"missing_key":true}')
		end
		state = { Known = {}, Pending = nil, Digests = {}, Gen = 0, Touched = now }
		states[Request.key] = state
	end
	state.Touched = now
	if state.Pending and Request.ack == state.Pending.Gen then
		state.Known = state.Pending.Map
	end
	local place = current(state.Known)
	local sources = place.Sources
	state.Gen += 1
	state.Pending = { Gen = state.Gen, Map = sources }
	local head = string.format('{"gen":%d,"place_id":%d', state.Gen, game.PlaceId)
		.. ',"ambiguous":' .. list(place.Ambiguous)
		.. ',"not_utf8":' .. list(place.NotUtf8)
		.. ',"backups":' .. list(place.Backups)
	if Request.reset then
		state.Known = {}
		return reply(head .. ',"reset":true}')
	end
	local added, changed, removed = {}, {}, {}
	for path, source in sources do
		local known = state.Known[path]
		if known == nil then
			table.insert(added, path)
		elseif known ~= source then
			table.insert(changed, path)
		end
	end
	for path in state.Known do
		if sources[path] == nil then
			table.insert(removed, path)
		end
	end
	table.sort(added)
	table.sort(changed)
	table.sort(removed)
	local body = head .. ',"drafts":' .. draftRows(place.Drafts, state.Digests) .. ',"added":' .. list(added) .. ',"changed":' .. list(changed) .. ',"removed":' .. list(removed) .. "}"
	if #body > Request.budget then
		return reply(head .. ',"overflow":true}')
	end
	return reply(body)
elseif Request.op == "backups" then
	return reply('{"backups":' .. list(current({}).Backups) .. "}")
elseif Request.op == "drop" then
	states[Request.key] = nil
	return reply('{"dropped":true}')
end
error("lsp-sync-op: unknown op " .. tostring(Request.op))
