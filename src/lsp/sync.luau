-- Language-server freshness: compares each script's Source with the copy the broker last
-- acknowledged, kept in `shared.__HarnessLsp[key]`, and returns added, changed and removed paths.
-- The copies are references to Studio's own strings, so nothing is duplicated or written out.
-- Subtrees whose root has the attribute `HarnessBackup = true` are skipped and listed.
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

local function current(): ({ [string]: string }, { string }, { string })
	local sources, counts, backups = {}, {}, {}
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
			table.insert(backups, instancePath(instance))
			return
		end
		if not SCRIPT_CLASSES[instance.ClassName] then
			return
		end
		if next(backupRoots) ~= nil and insideBackup(instance) then
			return
		end
		local ok, source = pcall(function()
			return (instance :: any).Source
		end)
		if not ok or type(source) ~= "string" then
			return
		end
		local path = instancePath(instance)
		counts[path] = (counts[path] or 0) + 1
		sources[path] = source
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
	local ambiguous = {}
	for path, count in counts do
		if count > 1 then
			sources[path] = nil
			table.insert(ambiguous, path)
		end
	end
	table.sort(ambiguous)
	table.sort(backups)
	return sources, ambiguous, backups
end

local function list(paths: { string }): string
	local out = table.create(#paths)
	for index, path in paths do
		out[index] = quote(path)
	end
	return "[" .. table.concat(out, ",") .. "]"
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
		state = { Known = {}, Pending = nil, Gen = 0, Touched = now }
		states[Request.key] = state
	end
	state.Touched = now
	if state.Pending and Request.ack == state.Pending.Gen then
		state.Known = state.Pending.Map
	end
	local sources, ambiguous, backups = current()
	state.Gen += 1
	state.Pending = { Gen = state.Gen, Map = sources }
	local head = string.format(
		'{"gen":%d,"place_id":%d,"ambiguous":%s,"backups":%s',
		state.Gen,
		game.PlaceId,
		list(ambiguous),
		list(backups)
	)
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
	local body = head .. ',"added":' .. list(added) .. ',"changed":' .. list(changed) .. ',"removed":' .. list(removed) .. "}"
	if #body > Request.budget then
		return reply(head .. ',"overflow":true}')
	end
	return reply(body)
elseif Request.op == "backups" then
	local _, _, backups = current()
	return reply('{"backups":' .. list(backups) .. "}")
elseif Request.op == "drop" then
	states[Request.key] = nil
	return reply('{"dropped":true}')
end
error("lsp-sync-op: unknown op " .. tostring(Request.op))
