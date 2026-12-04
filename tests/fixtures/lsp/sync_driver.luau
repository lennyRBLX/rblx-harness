-- Appended to the studio_link Lute mock DataModel; `syncProgram` wraps src/lsp/sync.luau.
local function call(request)
	local text = syncProgram(json.serialize(request))
	assert(string.sub(text, 1, 5) == "<<HR\n" and string.sub(text, -5) == "\nHR>>", "markers")
	return json.deserialize(string.sub(text, 6, -6))
end
local function count(list)
	return if list == nil or list == json.null then 0 else #list
end

local missing = call({ op = "diff", key = "absent", budget = 100000 })
assert(missing.missing_key == true, "unknown key asks for a reset")

local reset = call({ op = "diff", key = "k", reset = true, budget = 100000 })
assert(reset.reset == true and reset.gen == 1 and reset.place_id == 4242, "reset")
local clean = call({ op = "diff", key = "k", ack = reset.gen, budget = 100000 })
assert(count(clean.added) + count(clean.changed) + count(clean.removed) == 0, "acknowledged snapshot is clean")

server.Source = "print(9)\n"
add(packages, "ModuleScript", "New", "return 2\n")
packages:FindFirstChild("Same"):Destroy()
local first = call({ op = "diff", key = "k", ack = clean.gen, budget = 100000 })
assert(count(first.changed) == 1 and first.changed[1] == "ServerScriptService/Server", "changed")
assert(count(first.added) == 1 and first.added[1] == "ReplicatedStorage/Packages/New", "added")
assert(count(first.removed) == 1 and first.removed[1] == "ReplicatedStorage/Packages/Same", "removed")

-- Without the acknowledgement the same changes come back.
local again = call({ op = "diff", key = "k", ack = 0, budget = 100000 })
assert(count(again.changed) == 1 and count(again.added) == 1 and count(again.removed) == 1, "unacknowledged")

add(packages, "ModuleScript", "New", "return 3\n")
local dup = call({ op = "diff", key = "k", ack = again.gen, budget = 100000 })
assert(count(dup.ambiguous) == 1 and dup.ambiguous[1] == "ReplicatedStorage/Packages/New", "ambiguous")
assert(count(dup.removed) == 1 and dup.removed[1] == "ReplicatedStorage/Packages/New", "ambiguous path closes")

call({ op = "diff", key = "small", reset = true, budget = 100000 })
local overflow = call({ op = "diff", key = "small", budget = 120 })
assert(overflow.overflow == true and overflow.added == nil, "overflow")

call({ op = "drop", key = "k" })
assert(call({ op = "diff", key = "k", budget = 100000 }).missing_key == true, "dropped")
print("SYNC_OK")
