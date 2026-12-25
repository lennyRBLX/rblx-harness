-- Per-frame bodies shared by the perf_audit rules: callbacks that repeat on a frame signal or a
-- frame bind, inline or bound to a local, and `m:step` methods. A Once callback runs for one
-- frame and is skipped.
local visitor = require("@std/syntax/visitor")
local syntax = require("../style_assess/stylelib")
local phaseBodies = require("../deny_scan/lib").phaseBodies

local perframe = {}

local FRAME_EVENTS = {
	Heartbeat = true, Stepped = true, RenderStepped = true, PreRender = true,
	PreAnimation = true, PreSimulation = true, PostSimulation = true,
}
local PHASES = table.clone(FRAME_EVENTS)
PHASES.BindToRenderStep, PHASES.BindToSimulation = true, true

function perframe.isEventConnection(node)
	local target = node.func
	if target.tag ~= "indexname" or (target.index.text ~= "Connect" and target.index.text ~= "ConnectParallel") then
		return false
	end
	local event = target.expression
	return event.tag == "indexname" and FRAME_EVENTS[event.index.text] == true
end

-- The bodies in source order.
function perframe.bodies(ast)
	local found = phaseBodies(ast, PHASES, true)
	local v = visitor.create()
	v.visitExprCall = function(node)
		-- The resolver reads method calls; this keeps Signal.Connect(Signal, function() end).
		if perframe.isEventConnection(node) then
			for _, pair in node.arguments do
				if pair.node.tag == "function" then
					found[pair.node.body] = "Connect"
				end
			end
		end
		return true
	end
	v.visitStatFunction = function(node)
		-- m:step is a genuine per-frame method; m:Start is where connections
		-- are REGISTERED — its own body is the once-only place hoists belong,
		-- so it is not collected
		local fname = node.name
		if fname.tag == "indexname" and fname.index.text == "step" then
			found[node.func.body] = "step"
		end
		return true
	end
	visitor.visitBlock(ast, v)
	local out = {}
	for body in found do
		table.insert(out, body)
	end
	table.sort(out, function(a, b)
		return syntax.before(a.location, b.location)
	end)
	return out
end

-- Tracks what surrounds the node `v` visits. `at.loops` counts the loops that repeat it within its
-- own function: a `for` header runs once, a `while` or `until` condition repeats. `at.body` is the
-- body of the function made around it, false in the block where the walk starts. `at.variables`
-- holds what the visited `for` loops bind.
function perframe.track(v)
	local at = { loops = 0, body = false, variables = {} }
	local repeats, outer = {}, {}
	local function loop(stat)
		repeats[stat.body] = true
		if stat.condition then
			repeats[stat.condition] = true
		end
		return true
	end
	local function enter(node)
		at.loops += if repeats[node] then 1 else 0
		return true
	end
	local function leave(node)
		at.loops -= if repeats[node] then 1 else 0
	end
	v.visitStatWhile, v.visitStatRepeat = loop, loop
	v.visitStatFor = function(stat)
		at.variables[stat.variable] = true
		return loop(stat)
	end
	v.visitStatForIn = function(stat)
		for _, pair in stat.variables do
			at.variables[pair.node] = true
		end
		return loop(stat)
	end
	v.visitStatBlock, v.visitStatBlockEnd = enter, leave
	v.visitExpr, v.visitExprEnd = enter, leave
	v.visitExprFunction = function(fn)
		table.insert(outer, { loops = at.loops, body = at.body })
		at.loops, at.body = 0, fn.body
		return true
	end
	v.visitExprFunctionEnd = function()
		local last = table.remove(outer)
		at.loops, at.body = last.loops, last.body
	end
	return at
end

return perframe
