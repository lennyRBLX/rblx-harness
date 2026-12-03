-- Advisory: Jest spec globals must come from explicit imports.
local lib = require("../stylelib")
local name = "WRIT60"
local globals = {
	afterAll = true, afterEach = true, beforeAll = true, beforeEach = true,
	describe = true, expect = true, expectExtended = true, fdescribe = true, fit = true, it = true, jest = true,
	test = true, xdescribe = true, xit = true, xtest = true,
}

local function lint(ast, sourcepath)
	local out, seen = {}, {}
	if not lib.specSubject(sourcepath) then
		return out
	end
	lib.walk(ast, {
		visitExprGlobal = function(node)
			local key = node.name.text
			if globals[key] and not seen[key] then
				seen[key] = true
				table.insert(out, lib.violation(name, node.location, "implicit Jest global " .. key,
					"import " .. key .. " from JestGlobals", sourcepath))
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
