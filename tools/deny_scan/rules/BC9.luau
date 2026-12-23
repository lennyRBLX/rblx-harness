-- Move the Humanoid after the default controls have run.
local syntax = require("../../style_assess/stylelib")
local lib = require("../lib")
local rule = require("../deny_table").BC9

local PHASES = { Heartbeat = true, Stepped = true, PostSimulation = true }

local function lint(ast, sourcepath, context)
	local out = {}
	local remedy = context.options.message or rule.message
	for body, phase in lib.phaseBodies(ast, PHASES) do
		syntax.walk(body, {
			visitExprFunction = function() return false end,
			visitExprCall = function(call)
				if syntax.methodCall(call) == "Move" then
					table.insert(out, lib.violation(rule.id, call.location, "Move in " .. phase, remedy, sourcepath))
				end
			end,
		})
	end
	return out
end

return table.freeze({ name = rule.id, lint = lint })
