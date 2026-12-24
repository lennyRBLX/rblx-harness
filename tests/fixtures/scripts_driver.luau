-- Appended to the studio_link Lute mock DataModel; `sizeProgram` wraps src/spill_lines.luau.
local function call(program, request)
	local text = program(json.serialize(request))
	assert(string.sub(text, 1, 5) == "<<HR\n" and string.sub(text, -5) == "\nHR>>", "markers")
	return json.deserialize(string.sub(text, 6, -6)), #text
end
local function absent(value): boolean
	return value == nil or value == json.null
end

services.HttpService.JSONEncode = function(_, value)
	return json.serialize(value)
end
-- A Studio dot path that does not resolve names the one dotted script it fits.
local tests = add(replicated, "Folder", "Tests")
add(tests, "Script", "LIVE.Combat", "print(1)\nprint(2)\n")
add(tests, "Folder", "LIVE.Folder")
add(add(replicated, "Folder", "Twin.A"), "Script", "B", "")
add(add(replicated, "Folder", "Twin"), "Script", "A.B", "")
local function size(path, dots)
	return call(sizeProgram, { path = path, dots = dots, limit = 24000 })
end
assert(size("ReplicatedStorage/Tests/LIVE.Combat", "ReplicatedStorage.Tests.LIVE.Combat").lines == 2, "lines")

-- Characters are counted as Studio's script_read numbers them, for the whole script or a range.
local combat = "ReplicatedStorage/Tests/LIVE.Combat"
local whole = call(sizeProgram, { path = combat, dots = "", limit = 24000 })
assert(whole.chars == 2 * #"1:print(1)\n" and whole.fits == 2, "whole " .. whole.chars)
local tight = call(sizeProgram, { path = combat, dots = "", limit = whole.chars - 1 })
assert(tight.chars == whole.chars and tight.fits == 1, "the lines that fit")
services.ScriptEditorService.GetEditorSource = function()
	return "é\n\nlast"
end
local range = call(sizeProgram, { path = combat, dots = "", first = 2, last = 90, limit = 24000 })
assert(range.lines == 3 and range.chars == #"2:\n3:last\n" and range.fits == 3, "range")
local accent = call(sizeProgram, { path = combat, dots = "", first = 1, last = 1, limit = 3 })
assert(accent.chars == 4 and accent.fits == 0, "a character counts once")
services.ScriptEditorService.GetEditorSource = function(_, target)
	return target.Source
end

local dotted = size("ReplicatedStorage/Tests/LIVE/Combat", "ReplicatedStorage.Tests.LIVE.Combat")
assert(dotted.missing == "missing" and dotted.dotted == "ReplicatedStorage/Tests/LIVE.Combat", "dotted")
for path, dots in {
	["ReplicatedStorage/Tests/LIVE/Folder"] = "ReplicatedStorage.Tests.LIVE.Folder",
	["ReplicatedStorage/Twin/A/C"] = "ReplicatedStorage.Twin.A.C",
	["ReplicatedStorage/Tests/New"] = "ReplicatedStorage.Tests.New",
	["A%2FB"] = "ReplicatedStorage.Packages.A/B",
} do
	local row = size(path, dots)
	assert(not absent(row.missing) and absent(row.dotted), dots)
end
local backup = add(replicated, "Folder", "Copies")
backup:SetAttribute("HarnessBackup", true)
add(backup, "Script", "LIVE.Combat", "")
assert(absent(size("ReplicatedStorage/Copies/LIVE/Combat", "ReplicatedStorage.Copies.LIVE.Combat").dotted), "backup")
local twins = size("ReplicatedStorage/Twin/A/B", "ReplicatedStorage.Twin.A.B")
assert(twins.missing == "missing" and absent(twins.dotted), "two scripts fit")
print("SCRIPTS_OK")
