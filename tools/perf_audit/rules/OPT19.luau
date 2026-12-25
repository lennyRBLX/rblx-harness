-- OPT19: resolve once, reuse every frame. RaycastParams and ignore lists build once and update on
-- events, and Instance lookups happen outside the frame. A constructor or lookup call inside a
-- detected per-frame body is the violation.
local visitor = require("@std/syntax/visitor")
local syntax = require("../../style_assess/stylelib")
local lib = require("../../replication_audit/lib")
local perframe = require("../perframe")

local name = "OPT19"
local LOOKUPS = {
	FindFirstChild = true, FindFirstChildOfClass = true, FindFirstChildWhichIsA = true,
	WaitForChild = true, GetChildren = true, GetDescendants = true,
}

local function lint(ast, sourcepath, context)
	local out = {}
	for _, body in perframe.bodies(ast) do
		-- A function made in the body may run later, so its lookups are left alone.
		local functions = 0
		local v = visitor.create()
		v.visitExprFunction = function()
			functions += 1
			return true
		end
		v.visitExprFunctionEnd = function()
			functions -= 1
		end
		v.visitExprCall = function(node)
			local f = node.func
			local method = syntax.methodCall(node)
			if f.tag == "indexname" and f.index.text == "new" and f.expression.tag == "global" and f.expression.name.text == "RaycastParams" then
				table.insert(
					out,
					lib.violation(name, node.location, "RaycastParams built per frame", "hoist to a module-level constant, update on events", sourcepath)
				)
			elseif LOOKUPS[method] and functions == 0 then
				table.insert(
					out,
					lib.violation(name, node.location, method .. " per frame", "resolve it once outside the frame and keep the result", sourcepath)
				)
			end
			return true
		end
		visitor.visitBlock(body, v)
	end
	return out
end

return table.freeze({ name = name, lint = lint })
