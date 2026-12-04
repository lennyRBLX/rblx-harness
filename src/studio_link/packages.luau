-- Package probe (shared.__HarnessPackages is never set): for each requested root reports its
-- class, the PackageId and VersionNumber of its PackageLink, the script count, a content digest
-- of the sorted "<path>\t<script digest>\n" lines of its scripts and the place-specific
-- instances under it. It returns no script text and writes nothing.
local PLACE_NAMES = {}
for _, name in Request.place_names or {} do
	PLACE_NAMES[name] = true
end
local LIMIT = 20

local function linkJson(root: Instance): string
	local link = root:FindFirstChildOfClass("PackageLink")
	if not link then
		return "null"
	end
	local okId, id = pcall(function()
		return tostring((link :: any).PackageId)
	end)
	local okVersion, version = pcall(function()
		return (link :: any).VersionNumber
	end)
	local versionText = "null"
	if okVersion and type(version) == "number" and version == version and version >= 0 then
		versionText = string.format("%d", version)
	end
	return '{"id":' .. (if okId then quote(id) else "null") .. ',"version":' .. versionText .. "}"
end

local rows = {}
for _, path in Request.roots do
	local root, cause = resolve(path)
	if not root then
		table.insert(rows, '{"path":' .. quote(path) .. ',"status":' .. quote(tostring(cause)) .. "}")
		continue
	end
	local children = {}
	for _, name in (Request.place_children or {})[path] or {} do
		children[name] = true
	end
	local lines = {}
	local place = {}
	local placeCount = 0
	local function visit(instance: Instance, descendant: boolean)
		if SCRIPT_CLASSES[instance.ClassName] then
			table.insert(lines, instancePath(instance) .. "\t" .. digest((instance :: any).Source))
		end
		if not descendant then
			return
		end
		local direct = instance.Parent == root and children[instance.Name]
		if instance:GetAttribute("HarnessPlace") ~= nil or PLACE_NAMES[instance.Name] or direct then
			placeCount += 1
			if #place < LIMIT then
				table.insert(place, quote(instancePath(instance)))
			end
		end
	end
	visit(root, false)
	for _, descendant in root:GetDescendants() do
		visit(descendant, true)
	end
	table.sort(lines)
	local listing = if #lines > 0 then table.concat(lines, "\n") .. "\n" else ""
	table.insert(rows, '{"path":' .. quote(path) .. ',"status":"present","class":' .. quote(root.ClassName)
		.. ',"link":' .. linkJson(root) .. ',"scripts":' .. tostring(#lines) .. ',"digest":' .. quote(digest(listing))
		.. ',"place_code":[' .. table.concat(place, ",") .. '],"place_code_count":' .. tostring(placeCount) .. "}")
end
return reply('{"place_id":' .. string.format("%d", game.PlaceId) .. ',"roots":[' .. table.concat(rows, ",") .. "]}")
