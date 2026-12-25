-- Reject invalid AnimationConstraint writes and advise on joint update timing.
local syntax = require("../../style_assess/stylelib")
local lib = require("../lib")
local rule = require("../deny_table").BC10

local PHASES = {
	RenderStepped = true, PreRender = true, BindToRenderStep = true,
	PreAnimation = true, PostSimulation = true, Heartbeat = true,
}
local INVALID = { C0 = true, C1 = true, Part0 = true, Part1 = true }
local CLASS = "AnimationConstraint"

local function lint(ast, sourcepath, context)
	local out = {}
	local classes = lib.writtenClasses(ast)
	local remedy = context.options.message or rule.message

	local function check(target)
		local member = syntax.member(target)
		if INVALID[member] and classes[target] == CLASS then
			local finding = lib.violation(rule.id, target.location, CLASS .. "." .. member, remedy, sourcepath)
			finding.severity = "error"
			table.insert(out, finding)
		end
	end

	syntax.walk(ast, {
		visitStatAssign = function(stat)
			for _, pair in stat.variables do check(pair.node) end
		end,
		visitStatCompoundAssign = function(stat) check(stat.variable) end,
	})

	for body, phase in lib.phaseBodies(ast, PHASES) do
		syntax.walk(body, {
			visitExprFunction = function() return false end,
			visitStatAssign = function(stat)
				for _, pair in stat.variables do
					-- A bone without an Animator may take its pose in any of these phases.
					if syntax.member(pair.node) == "Transform" and classes[pair.node] ~= "Bone" then
						table.insert(out, lib.violation(rule.id, pair.node.location, "Transform in " .. phase,
							"For joints driven by an Animator, write Transform from BindToSimulation.", sourcepath))
					end
				end
			end,
		})
	end
	return out
end

return table.freeze({ name = rule.id, lint = lint })
