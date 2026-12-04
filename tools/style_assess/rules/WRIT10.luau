-- WRIT10: module names are bare feature nouns — never XService / XController.
local lib = require("../stylelib")

local name = "WRIT10"

local function lint(ast, sourcepath, context)
	local p = lib.scope.instancePath(sourcepath)
	if not (p:find("/Services/", 1, true) or p:find("/Controllers/", 1, true)) then
		return {}
	end
	local stem = lib.scope.name(sourcepath)
	if stem:find("Service", 1, true) or stem:find("Controller", 1, true) then
		local bare = stem:gsub("Service", ""):gsub("Controller", "")
		return {
			lib.violation(name, lib.at(1, 1), stem, "name after the feature: " .. bare, sourcepath),
		}
	end
	return {}
end

return table.freeze({ name = name, lint = lint })
