-- OPT27: a per-frame callback logs and serializes nothing, builds no strings and starts no thread
-- per item. No loop appends to a string with `..=`. In both places, string functions are called
-- through the library.
local visitor = require("@std/syntax/visitor")
local syntax = require("../../style_assess/stylelib")
local lib = require("../../replication_audit/lib")
local perframe = require("../perframe")

local name = "OPT27"
-- The string functions. A loop outside a frame reports only those with a fast builtin call, which
-- the method form skips; the others cost nearly the same either way.
local STRING = {
	byte = true, sub = true, len = true,
	find = false, match = false, gmatch = false, gsub = false, lower = false, upper = false,
	rep = false, reverse = false, split = false, format = false,
}

local function lint(ast, sourcepath)
	local out, frames = {}, {}
	for _, body in perframe.bodies(ast) do
		frames[body] = true
	end
	local function report(node, subject, remedy)
		table.insert(out, lib.violation(name, node.location, subject, remedy, sourcepath))
	end
	local v = visitor.create()
	-- A function made in a per-frame body may run later, so only the body's own code is per frame.
	local at = perframe.track(v)
	-- Pieces of a string that is reported whole, and the message of an error, which ends the frame.
	local pieces = {}
	local function skip(node)
		pieces[syntax.unwrap(node)] = true
	end
	local function build(node, parts)
		if frames[at.body] and not pieces[node] then
			report(node, "string built per frame", "precompute names and keys outside the callback and reuse them")
		end
		for _, part in parts do
			skip(part)
		end
		return true
	end
	v.visitStatCompoundAssign = function(stat)
		if stat.operand.text == "..=" then
			if at.loops > 0 then
				report(stat, "..= in a loop", "each append copies the whole string; collect the pieces and join them once with table.concat")
				skip(stat.value)
			else
				build(stat, { stat.value })
			end
		end
		return true
	end
	v.visitExprBinary = function(node)
		return if node.operator.text == ".." then build(node, { node.lhsOperand, node.rhsOperand }) else true
	end
	v.visitExprInterpString = function(node)
		return if #node.expressions > 0 then build(node, node.expressions) else true
	end
	v.visitExprCall = function(call)
		local frame = frames[at.body]
		local global, method = syntax.globalCall(call), syntax.methodCall(call)
		local head = call.func
		local member = syntax.member(head)
		if frame then
			local subject = if global == "print" or global == "warn" then global
				elseif member == "format" and syntax.global(head.expression, "string") then "string.format"
				elseif member == "JSONEncode" then "JSONEncode"
				else nil
			if subject then
				report(call, subject, "aggregate per-frame data and report outside the callback")
			elseif at.loops > 0 and member == "spawn" and syntax.global(head.expression, "task") then
				report(call, "task.spawn per item", "run the batch in one thread")
			end
			if subject or global == "error" then
				for _, pair in call.arguments do
					skip(pair.node)
				end
			end
		end
		if STRING[method] ~= nil and (frame or at.loops > 0 and STRING[method]) then
			local receiver = syntax.chainText(head.expression) or "s"
			if receiver ~= "self" then
				report(call, ":" .. method .. " method call", "call it through the library, as string." .. method
					.. "(" .. receiver .. (if #call.arguments > 0 then ", …)" else ")"))
			end
		end
		return true
	end
	visitor.visitBlock(ast, v)
	return out
end

return table.freeze({ name = name, lint = lint })
