-- OPT18: per-frame part moves batch into one workspace:BulkMoveTo, bones animate through
-- Bone.Transform, and buffers table.clear, never realloc. Two CFrame writes in a body, or one
-- CFrame write or PivotTo in a loop, are a batch. A receiver proven to be a Bone, Camera or
-- Attachment is no part. A table bound to a local in a per-frame loop, or a function there that
-- captures a loop variable, is allocated once per item. Guarantee on table.clear versus realloc;
-- lean on the rest.
local visitor = require("@std/syntax/visitor")
local syntax = require("../../style_assess/stylelib")
local lib = require("../../replication_audit/lib")
local writtenClasses = require("../../deny_scan/lib").writtenClasses
local perframe = require("../perframe")

local name = "OPT18"
local MOVE = "move the parts in one workspace:BulkMoveTo with Enum.BulkMoveMode.FireCFrameChanged and reuse both arrays; "
	.. "use FireAllEvents when something listens for Position or Orientation"
local POSE = "write Bone.Transform; this property costs two to three times as much, replicates and moves the rest pose"
local REST = { CFrame = true, Position = true, WorldCFrame = true, WorldPosition = true }

-- Whether `fn` reads one of the `variables`, which makes it a new closure for each item.
local function captures(fn, variables)
	local found = false
	local v = visitor.create()
	v.visitExprLocal = function(node)
		found = found or variables[node["local"]] == true
		return true
	end
	visitor.visitBlock(fn.body, v)
	return found
end

local function lint(ast, sourcepath, context)
	local out = {}
	local moduleLocals = lib.moduleLocals(ast)
	local classes = writtenClasses(ast)
	local function report(node, subject, remedy)
		table.insert(out, lib.violation(name, node.location, subject, remedy, sourcepath))
	end
	for _, body in perframe.bodies(ast) do
		local single = {}
		local v = visitor.create()
		local at = perframe.track(v)
		-- A function made in the body may run later, so its loops and bone writes are left alone.
		local function looped()
			return at.loops > 0 and not at.body
		end
		local function write(target)
			local member, class = syntax.member(target), classes[target]
			if class == "Bone" and REST[member] then
				if not at.body then
					report(target, "Bone." .. member .. " per frame", POSE)
				end
			elseif member == "CFrame" and not class then
				if looped() then
					report(target, "CFrame write in a per-frame loop", MOVE)
				else
					table.insert(single, target)
				end
			end
		end
		local enter = v.visitExprFunction
		v.visitExprFunction = function(fn)
			if looped() and captures(fn, at.variables) then
				report(fn, "closure per item in a per-frame loop", "make one function outside the loop and pass it the loop value")
			end
			return enter(fn)
		end
		v.visitStatLocalDeclaration = function(stat)
			for i, pair in stat.variables do
				local value = syntax.unwrap(syntax.value(stat, i))
				if looped() and value and value.tag == "table" then
					report(value, pair.node.name.text .. " table per item in a per-frame loop",
						"hoist it out of the loop and reuse it with table.clear")
				end
			end
			return true
		end
		v.visitStatAssign = function(stat)
			for i, pair in stat.variables do
				local t = pair.node
				write(t)
				-- buffer realloc: a module-level local reassigned to {} per frame
				if t.tag == "local" and moduleLocals[t["local"]] ~= nil then
					local valuePair = stat.values[i]
					if valuePair and valuePair.node.tag == "table" and #valuePair.node.entries == 0 then
						report(t, t.token.text .. " = {} per frame", "table.clear, never realloc")
					end
				end
			end
			return true
		end
		v.visitStatCompoundAssign = function(stat)
			write(stat.variable)
			return true
		end
		v.visitExprCall = function(call)
			if looped() and syntax.methodCall(call) == "PivotTo" then
				report(call, "PivotTo in a per-frame loop", MOVE)
			end
			return true
		end
		visitor.visitBlock(body, v)
		if #single >= 2 then
			report(single[1], #single .. " per-frame CFrame writes", MOVE)
		end
	end
	return out
end

return table.freeze({ name = name, lint = lint })
