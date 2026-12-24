-- __HarnessDrafts: compares each script's editor draft with its stored source. For a draft that
-- differs it returns both digests and the lines between the common first and last lines.
-- CRLF reads as LF. Subtrees whose root has the attribute `HarnessBackup = true` are skipped.
local ScriptEditorService = game:GetService("ScriptEditorService")
local PLACE_SERVICES = {
	"Workspace", "Lighting", "MaterialService", "ReplicatedFirst", "ReplicatedStorage",
	"ServerScriptService", "ServerStorage", "StarterGui", "StarterPack", "StarterPlayer",
	"Teams", "SoundService", "Chat", "TextChatService", "LocalizationService", "TestService",
}

local function lines(source: string): { string }
	local text = (string.gsub(source, "\r\n", "\n"))
	return string.split(text, "\n")
end

local function between(from: { string }, first: number, last: number): string
	return quote(table.concat(from, "\n", first, last))
end

local drafts = {}
local checked = 0
local seen = {}
local function compare(instance: Instance)
	if seen[instance] or not SCRIPT_CLASSES[instance.ClassName] then
		return
	end
	seen[instance] = true
	local ok, stored, draft = pcall(function()
		return (instance :: any).Source, ScriptEditorService:GetEditorSource(instance :: any)
	end)
	if not ok or type(stored) ~= "string" or type(draft) ~= "string" then
		return
	end
	checked += 1
	if stored == draft then
		return
	end
	local old, new = lines(stored), lines(draft)
	local head = 0
	while head < #old and head < #new and old[head + 1] == new[head + 1] do
		head += 1
	end
	local tail = 0
	while tail < #old - head and tail < #new - head and old[#old - tail] == new[#new - tail] do
		tail += 1
	end
	if head == #old and head == #new then
		return
	end
	local removed, added = #old - head - tail, #new - head - tail
	local text = nil
	local readable = utf8.len(stored) ~= nil and utf8.len(draft) ~= nil
	if readable then
		text = ',"stored_text":' .. between(old, head + 1, #old - tail)
			.. ',"draft_text":' .. between(new, head + 1, #new - tail)
	end
	local path = instancePath(instance)
	table.insert(drafts, {
		path = path,
		head = string.format(
			'{"path":%s,"stored":%s,"draft":%s,"utf8":%s,"line":%d,"removed":%d,"added":%d',
			quote(path),
			quote(digest(stored)),
			quote(digest(draft)),
			tostring(readable),
			head + 1,
			removed,
			added
		),
		text = text,
	})
end

local function visit(root: Instance)
	local ok, backup = pcall(root.GetAttribute, root, "HarnessBackup")
	if ok and backup == true then
		return
	end
	compare(root)
	local found, children = pcall(root.GetChildren, root)
	if found then
		for _, child in children do
			visit(child)
		end
	end
end

local missing = {}
if #Request.paths == 0 then
	for _, name in PLACE_SERVICES do
		local service = game:FindFirstChildOfClass(name)
		if service then
			visit(service)
		end
	end
else
	for _, path in Request.paths do
		local target, cause = resolve(path)
		if target then
			visit(target)
		else
			table.insert(missing, '{"path":' .. quote(path) .. ',"cause":' .. quote(cause or "missing") .. "}")
		end
	end
end
table.sort(drafts, function(a, b)
	return a.path < b.path
end)

-- Every draft is listed first; texts then fill what is left of the reply.
local used = 256
for _, row in missing do
	used += #row + 1
end
local listed = 0
for _, draft in drafts do
	if used + #draft.head + 2 > Request.budget then
		break
	end
	used += #draft.head + 2
	listed += 1
end
local rows = table.create(listed)
for index = 1, listed do
	local draft = drafts[index]
	local text = ""
	if draft.text and used + #draft.text <= Request.budget then
		text = draft.text
		used += #text
	end
	rows[index] = draft.head .. text .. "}"
end
return reply(string.format('{"place_id":%d,"checked":%d,"differing":%d,', game.PlaceId, checked, #drafts)
	.. '"missing":[' .. table.concat(missing, ",") .. '],"drafts":[' .. table.concat(rows, ",") .. "]}")
