-- Advisory: a spec should exercise its real subject.
local lib = require("../stylelib")
local name = "WRIT63"
local mocks = { doMock = true, mock = true, setMock = true, spyOn = true }

local function lint(ast, sourcepath)
	local subject = lib.specSubject(sourcepath)
	local out = {}
	if not subject then
		return out
	end
	local bindings = lib.bindings(ast)
	lib.walk(ast, {
		visitExprCall = function(call)
			local method = lib.member(call.func)
			if not mocks[method] or not call.arguments[1] then
				return
			end
			local receiver = lib.resolve(call.func.expression, bindings)
			if not lib.global(receiver, "jest") and lib.member(receiver) ~= "jest" then
				return
			end
			local target = lib.resolve(call.arguments[1].node, bindings)
			if target and lib.globalCall(target) == "require" and target.arguments[1] then
				target = lib.resolve(target.arguments[1].node, bindings)
			end
			local literal = lib.stringValue(target)
			local module = lib.member(target) or literal and literal:match("([^/]+)$")
			if module == subject then
				table.insert(out, lib.violation(name, call.location, "mock of spec subject " .. subject,
					"exercise the real subject and mock only its boundaries", sourcepath))
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
