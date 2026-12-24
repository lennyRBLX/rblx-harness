-- Runs the Studio link's read and commit programs against a mock DataModel under Lute.
-- The Rust test replaces the PROGRAM markers with the real programs wrapped as functions.
local json = require("@std/json")

local function newInstance(className: string, name: string?): any
	local data = { Name = name or className, ClassName = className, Children = {}, Parent = nil }
	if className == "Script" or className == "LocalScript" then
		data.RunContext = { Name = "Legacy" }
	end
	local instance = {}
	local methods = {}
	function methods.GetChildren()
		return table.clone(data.Children)
	end
	function methods.GetDescendants()
		local out = {}
		local function walk(node)
			for _, child in node:GetChildren() do
				table.insert(out, child)
				walk(child)
			end
		end
		walk(instance)
		return out
	end
	function methods.IsA(_, class)
		if class == "BaseScript" then
			return className == "Script" or className == "LocalScript"
		elseif class == "LuaSourceContainer" then
			return className == "Script" or className == "LocalScript" or className == "ModuleScript"
		end
		return class == className
	end
	function methods.FindFirstChild(_, childName)
		for _, child in data.Children do
			if child.Name == childName then
				return child
			end
		end
		return nil
	end
	function methods.FindFirstChildOfClass(_, class)
		for _, child in data.Children do
			if child.ClassName == class then
				return child
			end
		end
		return nil
	end
	function methods.GetAttribute(_, name)
		return if data.Attributes then data.Attributes[name] else nil
	end
	function methods.SetAttribute(_, name, value)
		data.Attributes = data.Attributes or {}
		data.Attributes[name] = value
	end
	function methods.Destroy()
		instance.Parent = nil
	end
	setmetatable(instance, {
		__index = function(_, key)
			if methods[key] then
				return methods[key]
			end
			if key == "Source" and data.Source == nil then
				error("Source is not a member of " .. className)
			end
			return data[key]
		end,
		__newindex = function(_, key, value)
			if key == "Parent" then
				if data.Parent then
					local siblings = rawget(getmetatable(data.Parent), "data").Children
					table.remove(siblings, table.find(siblings, instance) :: number)
				end
				data.Parent = value
				if value then
					table.insert(rawget(getmetatable(value), "data").Children, instance)
				end
			else
				data[key] = value
			end
		end,
		data = data,
	})
	return instance
end

local failOn = nil
local services = {
	HttpService = { JSONDecode = function(_, text)
		return json.deserialize(text)
	end },
	RunService = { IsRunning = function()
		return false
	end },
	ScriptEditorService = {
		GetEditorSource = function(_, target)
			return target.Draft or target.Source
		end,
		UpdateSourceAsync = function(_, target, callback)
			local text = callback(target.Source)
			if target == failOn then
				failOn = nil
				error("forced write failure")
			end
			target.Source = text
		end,
	},
}
local root = newInstance("DataModel", "Game")
root.PlaceId = 4242
game = setmetatable({}, { __index = function(_, key)
	if key == "GetService" then
		return function(_, name)
			return services[name]
		end
	end
	local value = root[key]
	if type(value) == "function" then
		return function(_, ...)
			return value(root, ...)
		end
	end
	return value
end })
getmetatable(game).data = getmetatable(root).data
Instance = { new = function(className)
	local made = newInstance(className)
	made.Source = ""
	return made
end }
shared = {}

local function add(parent, className, name, source)
	local made = newInstance(className, name)
	if source then
		made.Source = source
	end
	made.Parent = parent
	return made
end
local replicated = add(game, "ReplicatedStorage")
local packages = add(replicated, "Folder", "Packages")
local parts = {}
for index = 1, 3000 do
	table.insert(parts, "local v" .. index .. " = \"é\\t\1\"\r\n")
end
local big = add(packages, "ModuleScript", "Big", table.concat(parts))
local slash = add(packages, "ModuleScript", "A/B", "return 'é'\n")
add(packages, "ModuleScript", "Same", "return 1\n")
local server = add(add(game, "ServerScriptService"), "Script", "Server", "print(1)\n")
add(game, "CoreGui")

--@PROGRAM_READ
--@PROGRAM_COMMIT
--@PROGRAM_PROBE
--@PROGRAM_PACKAGES
--@PROGRAM_DRAFTS

local BUDGET = 2000
local function call(program, request)
	local text = program(json.serialize(request))
	assert(string.sub(text, 1, 5) == "<<HR\n" and string.sub(text, -5) == "\nHR>>", "markers")
	return json.deserialize(string.sub(text, 6, -6)), #text
end

local start = call(readProgram, { op = "start", id = "r1", roots = json.asArray({}) })
assert(start.place_id == 4242 and start.count == 4, "start count " .. tostring(start.count))
local rows, offset = {}, 0
while true do
	local page, size = call(readProgram, { op = "index", id = "r1", offset = offset, budget = BUDGET })
	assert(size <= BUDGET + 10, "index page " .. size)
	for _, row in page.rows do
		table.insert(rows, row)
	end
	if page.next == json.null or page.next == nil then
		break
	end
	offset = page.next
end
assert(#rows == 4 and rows[1][1] == "ReplicatedStorage/Packages/A%2FB", "index order " .. rows[1][1])
assert(rows[4][3] == "Legacy" and rows[1][3] == json.null, "run context")
local wanted, seen = {}, {}
for _, row in rows do
	if not seen[row[4]] then
		seen[row[4]] = true
		table.insert(wanted, row[4])
	end
end
call(readProgram, { op = "want", id = "r1", digests = wanted })
local texts, cursor, pages = {}, { 1, 0 }, 0
while true do
	local page, size = call(readProgram, { op = "texts", id = "r1", cursor = cursor, budget = BUDGET })
	assert(size <= BUDGET + 10, "text page " .. size)
	pages += 1
	for _, item in page.items do
		local text = texts[item[1]] or ""
		assert(#text == item[2], "chunk offset")
		texts[item[1]] = text .. item[3]
	end
	if page.next == json.null or page.next == nil then
		break
	end
	cursor = page.next
end
for _, row in rows do
	local instance = if row[1] == "ServerScriptService/Server" then server
		elseif row[1] == "ReplicatedStorage/Packages/Big" then big
		elseif row[1] == "ReplicatedStorage/Packages/A%2FB" then slash
		else packages:FindFirstChild("Same")
	assert(texts[row[4]] == instance.Source, "text of " .. row[1])
end
assert(pages > 40, "big text spans pages")
call(readProgram, { op = "clear", id = "r1" })
assert(next(shared.__HarnessRead) == nil, "slot cleared")
print("READ_OK", pages, rows[2][4])
local scoped = call(readProgram, { op = "start", id = "r2", roots = { "ReplicatedStorage/Packages/A%2FB" } })
assert(scoped.count == 1, "scoped read")
call(readProgram, { op = "clear", id = "r2" })
print("SCOPED_OK")

-- With `editor` the text is the open draft, and the row ends with the stored source's digest.
local storedText = services.ScriptEditorService.GetEditorSource
services.ScriptEditorService.GetEditorSource = function(_, target)
	return if target == server then "print(0)\n" else target.Source
end
for _, editor in { false, true } do
	call(readProgram, { op = "start", id = "r3", roots = { "ServerScriptService/Server" }, editor = editor })
	local row = call(readProgram, { op = "index", id = "r3", offset = 0, budget = BUDGET }).rows[1]
	assert((row[4] == rows[4][4]) == not editor, "draft digest")
	assert(row[6] == (if editor then rows[4][4] else json.null), "stored digest")
	call(readProgram, { op = "clear", id = "r3" })
end
services.ScriptEditorService.GetEditorSource = storedText
print("EDITOR_OK")
local digests = call(readProgram, { op = "digests", paths = {
	"ServerScriptService/Server", "ReplicatedStorage/Packages/A%2FB", "ReplicatedStorage/Missing", "",
} })
assert(#digests.paths == 4 and digests.paths[1][2][1] == rows[4][4], "server digest")
assert(digests.paths[2][2][1] == rows[1][4], "escaped path digest")
assert(#digests.paths[3][2] == 0 and #digests.paths[4][2] == 0, "missing paths have no digest")
assert(shared.__HarnessRead and next(shared.__HarnessRead) == nil, "digests keep no slot")
slash.Draft = server.Source
local drafts = call(readProgram, { op = "digests", editor = true, paths = {
	"ServerScriptService/Server", "ReplicatedStorage/Packages/A%2FB",
} })
slash.Draft = nil
assert(drafts.paths[1][2][1] == rows[4][4], "a script without a draft shows its source")
assert(drafts.paths[2][2][1] == rows[4][4], "a draft shows the editor's text")
print("DIGESTS_OK")

local function digestOf(instance)
	local out = call(commitProgram, { op = "readback", paths = { instance } })
	return out.entries[1].digest
end
local bigDigest, serverDigest = digestOf("ReplicatedStorage/Packages/Big"), digestOf("ServerScriptService/Server")
local stale = call(commitProgram, { op = "commit", id = "w1", entries = {
	{ path = "ServerScriptService/Server", expected = bigDigest, digest = rows[3][4], text = "return 1\n" },
} })
assert(stale.status == "refused" and stale.entries[1].status == "digest-mismatch", "mismatch refused")
assert(server.Source == "print(1)\n", "refusal wrote nothing")
print("REFUSED_OK")

local newText = "print(2)\n"
failOn = big
local created = { class = "ModuleScript", parent = "ServerScriptService", name = "New" }
local failed = call(commitProgram, { op = "commit", id = "w2", entries = {
	{ path = "ServerScriptService/New", expected = json.null, digest = rows[3][4], text = "return 1\n", create = created },
	{ path = "ServerScriptService/Server", expected = serverDigest, digest = DIGEST_PRINT2, text = newText },
	{ path = "ReplicatedStorage/Packages/Big", expected = bigDigest, digest = DIGEST_PRINT2, text = newText },
} })
assert(failed.status == "rolled_back", "rolled back: " .. tostring(failed.status) .. " " .. tostring(failed.reason))
assert(failed.entries[1].status == "restored" and failed.entries[2].status == "restored", "restored")
assert(failed.entries[3].status == "restored", "failing entry restored")
assert(server.Source == "print(1)\n" and server.Parent:FindFirstChild("New") == nil, "originals back")
assert(digestOf("ReplicatedStorage/Packages/Big") == bigDigest, "big intact")
print("ROLLBACK_OK")

call(commitProgram, { op = "stage", id = "w3", key = "0", index = 2, chunk = "(2)\n" })
call(commitProgram, { op = "stage", id = "w3", key = "0", index = 1, chunk = "print" })
local done = call(commitProgram, { op = "commit", id = "w3", entries = {
	{ path = "ServerScriptService/Server", expected = serverDigest, digest = DIGEST_PRINT2, staged = "0" },
	{ path = "ServerScriptService/New", expected = json.null, digest = rows[3][4], text = "return 1\n", create = created },
} })
assert(done.status == "committed", "committed: " .. tostring(done.reason))
assert(server.Source == newText and server.Parent:FindFirstChild("New").Source == "return 1\n", "written")
assert(next(shared.__HarnessWrite) == nil, "stage cleared")
print("COMMIT_OK", done.entries[1].digest)

local serverService = server.Parent
local folderCreate = { class = "Folder", parent = "ServerScriptService", name = "Tests" }
local specCreate = { class = "Script", parent = "ServerScriptService/Tests", name = "Fix.Shop" }
local stamp = { path = "ServerScriptService/Tests", name = "HarnessManaged", value = true }
failOn = big
local bigNow = digestOf("ReplicatedStorage/Packages/Big")
local undone = call(commitProgram, { op = "commit", id = "w4", entries = {
	{ path = "ServerScriptService/Tests", expected = json.null, digest = DIGEST_EMPTY, text = "", create = folderCreate },
	{ path = "ServerScriptService/Tests/Fix.Shop", expected = json.null, digest = DIGEST_PRINT2, text = newText, create = specCreate },
	{ path = "ReplicatedStorage/Packages/Big", expected = bigNow, digest = DIGEST_PRINT2, text = newText },
}, attributes = { stamp } })
assert(undone.status == "rolled_back", "folder rolled back: " .. tostring(undone.status) .. " " .. tostring(undone.reason))
assert(serverService:FindFirstChild("Tests") == nil, "folder removed")
assert(#undone.entries == 4 and undone.entries[4].status == "untouched", "attribute untouched")
local orphan = call(commitProgram, { op = "commit", id = "w5", entries = {
	{ path = "ServerScriptService/Other/X", expected = json.null, digest = DIGEST_PRINT2, text = newText,
		create = { class = "Script", parent = "ServerScriptService/Other", name = "X" } },
} })
assert(orphan.status == "refused" and orphan.entries[1].status == "parent-missing", "missing parent refused")
local made = call(commitProgram, { op = "commit", id = "w6", entries = {
	{ path = "ServerScriptService/Tests", expected = json.null, digest = DIGEST_EMPTY, text = "", create = folderCreate },
	{ path = "ServerScriptService/Tests/Fix.Shop", expected = json.null, digest = DIGEST_PRINT2, text = newText, create = specCreate },
}, attributes = { stamp, { path = "ServerScriptService/Server", name = "HarnessPlace", value = "Lobby" } } })
assert(made.status == "committed", "folder committed: " .. tostring(made.reason))
local tests = serverService:FindFirstChild("Tests")
assert(tests and tests.ClassName == "Folder" and tests:GetAttribute("HarnessManaged") == true, "folder stamped")
assert(tests:FindFirstChild("Fix.Shop").Source == newText, "spec created in the new folder")
assert(server:GetAttribute("HarnessPlace") == "Lobby", "existing instance stamped")
assert((made.entries[1].digest == json.null or made.entries[1].digest == nil) and made.entries[3].status == "attribute-set", "outcomes")
local back = call(commitProgram, { op = "readback", paths = { "ServerScriptService/Tests" } })
assert(back.entries[1].status == "folder", "folder readback")
print("FOLDER_OK")

local probed = call(probeProgram, { paths = { "ServerScriptService/Tests", "ServerScriptService/Nope" } })
assert(probed.place_id == 4242, "probe place")
assert(probed.entries[1].class == "Folder" and probed.entries[1].attributes.HarnessManaged == true, "probe attributes")
assert(probed.entries[2].status == "missing", "probe missing")
print("PROBE_OK")

local shared_root = add(replicated, "Folder", "Shared")
local link = add(shared_root, "PackageLink", "PackageLink")
link.PackageId = "rbxassetid://77"
link.VersionNumber = 5
add(shared_root, "ModuleScript", "X", "return 1\n")
add(add(shared_root, "Folder", "Sub"), "ModuleScript", "Y", "return 2\n")
add(shared_root, "Folder", "Lobby"):SetAttribute("HarnessPlace", "Lobby")
add(shared_root, "Folder", "PlaceServices")
add(shared_root, "ModuleScript", "Round", "return 3\n")
local listed = call(packagesProgram, {
	roots = { "ReplicatedStorage/Shared", "ReplicatedStorage/Nope", "ServerScriptService/Server" },
	place_names = { "PlaceServices" },
	place_children = { ["ReplicatedStorage/Shared"] = { "Round" } },
})
assert(listed.place_id == 4242, "packages place")
local shared_row = listed.roots[1]
assert(shared_row.status == "present" and shared_row.class == "Folder", "packages root")
assert(shared_row.link.id == "rbxassetid://77" and shared_row.link.version == 5, "packages link")
assert(shared_row.scripts == 3 and shared_row.place_code_count == 3, "packages counts")
assert(listed.roots[2].status == "missing", "packages missing root")
assert(listed.roots[3].link == json.null or listed.roots[3].link == nil, "packages unlinked script root")
assert(listed.roots[3].scripts == 1, "script root counts itself")
print("PACKAGES_OK", shared_row.digest)

local drafted = add(add(replicated, "Folder", "Drafts"), "ModuleScript", "A.B", "one\r\ntwo\r\nthree\r\n")
drafted.Draft = "one\ntwo \"2\"\nthree\nfour\n"
local newlines = add(drafted.Parent, "ModuleScript", "Newlines", "a\r\nb\r\n")
newlines.Draft = "a\nb\n"
local huge = add(drafted.Parent, "ModuleScript", "Huge", "return 1\n")
huge.Draft = string.rep("x", 4000)
local copy = add(add(drafted.Parent, "Folder", "Copies"), "ModuleScript", "Old", "return 1\n")
copy.Draft = "return 2\n"
copy.Parent:SetAttribute("HarnessBackup", true)
local all, replySize = call(draftsProgram, { paths = json.asArray({}), budget = BUDGET })
assert(replySize <= BUDGET, "drafts reply " .. replySize)
assert(all.place_id == 4242 and all.differing == 2 and #all.drafts == 2, "differing " .. tostring(all.differing))
local row = all.drafts[1]
assert(row.path == "ReplicatedStorage/Drafts/A.B", "drafts order " .. row.path)
assert(row.line == 2 and row.removed == 2 and row.added == 3, "drafts middle")
assert(row.stored_text == "two\nthree" and row.draft_text == "two \"2\"\nthree\nfour", "drafts text")
assert(all.drafts[2].path == "ReplicatedStorage/Drafts/Huge" and all.drafts[2].draft_text == nil, "huge omitted")
local one = call(draftsProgram, { paths = { "ReplicatedStorage/Drafts/Huge", "ReplicatedStorage/Nope" }, budget = 9000 })
assert(one.checked == 1 and #one.drafts[1].draft_text == 4000, "named draft")
assert(one.missing[1].path == "ReplicatedStorage/Nope" and one.missing[1].cause == "missing", "drafts missing")
print("DRAFTS_OK", row.stored, row.draft)
