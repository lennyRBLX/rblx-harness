-- WRIT31: prefer the BodyMover house form to a mover constraint that has a BodyMover
-- equivalent. Constraints without one, such as ropes, springs and Torque, pass, and so
-- does AlignOrientation: a rigid one holds a turning aim that a BodyGyro trails.
local visitor = require("@std/syntax/visitor")
local lib = require("../stylelib")

local name = "WRIT31"

local EQUIVALENTS = table.freeze({
	AlignPosition = "BodyPosition",
	AngularVelocity = "BodyAngularVelocity",
	LinearVelocity = "BodyVelocity",
	VectorForce = "BodyForce",
})

local function lint(ast, sourcepath)
	local out = {}
	local v = visitor.create()
	v.visitExprCall = function(node)
		local f = node.func
		if f.tag == "indexname" and f.index.text == "new" and f.expression.tag == "global" and f.expression.name.text == "Instance" then
			local args = lib.nodes(node.arguments)
			local value = lib.stringValue(args[1])
			local body = value and EQUIVALENTS[value]
			if body then
				table.insert(
					out,
					lib.violation(name, node.location, 'Instance.new("' .. value .. '")', "use " .. body .. ", the BodyMover house form", sourcepath)
				)
			end
		end
		return true
	end
	visitor.visitBlock(ast, v)
	return out
end

return table.freeze({ name = name, lint = lint })
