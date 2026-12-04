-- Describes the script a rule checks by instance path, ClassName and RunContext. The rule host
-- passes a description built from a Studio source entry; a bare string is read as an instance
-- path of a ModuleScript. Scope needles are instance-path fragments: "Services/PlayerData/"
-- matches PlayerData and its descendants, "Services/Payments" matches any name with that
-- prefix, and "ClassName=Script" matches a Script whose RunContext is not Client.
local scope = {}

local described = {}

local function unescape(segment)
	return (segment:gsub("%%(%x%x)", function(hex)
		return string.char(tonumber(hex, 16) :: number)
	end))
end

-- Builds the description the rule host passes for one Studio source entry.
function scope.entry(instancePath, className, runContext)
	local segments = string.split(instancePath, "/")
	return {
		instancePath = instancePath,
		name = unescape(segments[#segments] or ""),
		className = className,
		runContext = runContext,
	}
end

function scope.describe(sourcepath)
	if typeof(sourcepath) == "table" and sourcepath.instancePath ~= nil then
		return sourcepath
	end
	local text = if typeof(sourcepath) == "string" then sourcepath else ""
	local found = described[text]
	if not found then
		found = scope.entry(text, "ModuleScript", nil)
		described[text] = found
	end
	return found
end

-- The instance path with a leading separator, for fragment matching.
function scope.instancePath(sourcepath)
	return "/" .. scope.describe(sourcepath).instancePath
end

function scope.name(sourcepath)
	return scope.describe(sourcepath).name
end

function scope.serverScript(sourcepath)
	local description = scope.describe(sourcepath)
	return description.className == "Script" and description.runContext ~= "Client"
end

function scope.matches(sourcepath, needle)
	local className = needle:match("^ClassName=(%w+)$")
	if className then
		local description = scope.describe(sourcepath)
		return description.className == className
			and (className ~= "Script" or description.runContext ~= "Client")
	end
	return (scope.instancePath(sourcepath) .. "/"):find("/" .. needle, 1, true) ~= nil
end

function scope.inPaths(sourcepath, needles)
	if needles == nil or #needles == 0 then
		return true
	end
	for _, needle in needles do
		if scope.matches(sourcepath, needle) then
			return true
		end
	end
	return false
end

-- The module a `.spec` ModuleScript tests, or nil.
function scope.specSubject(sourcepath)
	return scope.name(sourcepath):match("^(.+)%.spec$")
end

-- The service that owns this script: the name below a Services folder, or nil.
function scope.serviceOwner(sourcepath)
	return (scope.instancePath(sourcepath) .. "/"):match("/Services/([^/]+)/")
end

return scope
