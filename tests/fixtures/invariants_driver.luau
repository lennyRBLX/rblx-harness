-- Appended to the studio_link Lute mock DataModel; `program` wraps src/checks/invariants.luau.
services.HttpService.JSONEncode = function(_, value)
	return json.serialize(value)
end
local function check(checks)
	local text = program(json.serialize({ checks = checks }))
	assert(string.sub(text, 1, 5) == "<<HR\n" and string.sub(text, -5) == "\nHR>>", "markers")
	return json.deserialize(string.sub(text, 6, -6)).rows
end
local function absent(value): boolean
	return value == nil or value == json.null
end
settings = function()
	return { Network = { IncomingReplicationLag = 0.25 } }
end

local workspace = add(game, "Workspace")
local door = add(workspace, "Part", "Door")
door.Anchored = true
door.Transparency = 0.5
door.Mass = math.huge
local rig = add(workspace, "Model", "Rig")
add(rig, "Folder", "Probe")
add(replicated, "Folder", "Probe")
add(add(game, "CoreGui"), "Folder", "Probe")

local rows = check({
	{ kind = "property", path = "Workspace/Door", property = "Anchored" },
	{ kind = "property", path = "Workspace/Door", property = "Transparency" },
	{ kind = "property", path = "Workspace/Door", property = "Mass" },
	{ kind = "property", path = "Workspace/Door", property = "PrimaryPart" },
	{ kind = "property", path = "Workspace/Door", property = "Source" },
	{ kind = "property", path = "Workspace/Gone", property = "Anchored" },
	{ kind = "property", path = "settings/Network", property = "IncomingReplicationLag" },
	{ kind = "property", path = "settings/Nothing", property = "IncomingReplicationLag" },
})
assert(rows[1].value == true and rows[2].value == 0.5 and rows[3].value == "inf", "values")
assert(rows[4].found == "present" and absent(rows[4].value) and absent(rows[4].error), "nil value")
assert(string.find(rows[5].error, "not a member", 1, true), "unreadable property")
assert(rows[6].found == "missing" and absent(rows[6].value), "missing instance")
assert(rows[7].value == 0.25, "settings object")
assert(rows[8].found == "missing", "unknown settings object")

-- The whole place is its own services: CoreGui does not count.
local names = check({
	{ kind = "absent_name", name = "Probe" },
	{ kind = "absent_name", name = "Probe", path = "Workspace" },
	{ kind = "absent_name", name = "Workspace" },
	{ kind = "absent_name", name = "Probe", path = "Workspace/Gone" },
})
assert(names[1].value == 2 and #names[1].at == 2, "whole place")
assert(names[2].value == 1 and names[2].at[1] == "Workspace/Rig/Probe", "under a root")
assert(names[3].value == 0, "a root is not under itself")
assert(names[4].found == "missing" and absent(names[4].value), "missing root")
for index = 1, 8 do
	add(rig, "Folder", "Many")
end
local many = check({ { kind = "absent_name", name = "Many" } })[1]
assert(many.value == 8 and #many.at == 5, "paths stop at five")
print("INVARIANTS_OK")
