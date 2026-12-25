-- Representation candidates only. No cardinality, frequency, or timing inference.
-- Neighboring bit calls with literal widths are noted inside loops only, where the cost repeats.
local visitor = require("@std/syntax/visitor")
local lib = require("../../replication_audit/lib")
local numberLiteral = require("../../deny_scan/lib").numberLiteral
local name = "OPT21"

local codecs = {
	JSONEncode = true, JSONDecode = true,
	CompressBuffer = true, DecompressBuffer = true,
	ComputeBufferHash = true, ComputeStringHash = true,
}

local PACKING = {
	writebits = "pack the fields inline with bit32 shifts and write the word once with a typed accessor",
	readbits = "read the word once with a typed accessor and split it with bit32.extract",
}
-- Statements that always run on to the next one.
local STRAIGHT = { ["local"] = true, assign = true, compoundassign = true, expression = true }

-- The bit calls of one statement in source order, and whether it calls anything else.
local function bitCalls(stat)
	local calls, other = {}, false
	local v = visitor.create()
	v.visitExprFunction = function() return false end
	v.visitExprCall = function(node)
		local chain = lib.chainText(node.func)
		local member = chain and chain:match("^buffer%.(%a+)$")
		if PACKING[member] then
			local args = lib.nodes(node.arguments)
			local target = args[1]
			table.insert(calls, {
				node = node,
				member = member,
				target = target and (target["local"] or lib.chainText(target)),
				bits = numberLiteral(args[3]),
				count = 1,
			})
		else
			other = true
		end
		return true
	end
	visitor.visitStatement(stat, v)
	return calls, other
end

-- Runs of two or more neighboring calls on one buffer whose literal widths fit one 32-bit word.
local function wordRuns(block)
	local runs, run = {}, nil
	for _, stat in block.statements do
		local calls, other = {}, true
		if STRAIGHT[stat.tag] then
			calls, other = bitCalls(stat)
		end
		if other and #calls == 0 then
			run = nil
		end
		for _, call in calls do
			if not call.target or not call.bits then
				run = nil
			elseif run and run.member == call.member and run.target == call.target and run.bits + call.bits <= 32 then
				run.bits += call.bits
				run.count += 1
				if run.count == 2 then
					table.insert(runs, run)
				end
			else
				run = call
			end
		end
	end
	return runs
end

local function lint(ast, sourcepath, context)
	local out = {}
	local function note(node, subject, action)
		table.insert(out, lib.violation(name, node.location, subject .. " candidate", action .. "; size/frequency/phase and measured benefit unknown", sourcepath))
	end
	local v = visitor.create()
	v.visitExprCall = function(node)
		local f = node.func
		if f.tag ~= "indexname" then return true end
		local owner = if f.expression.tag == "global" then f.expression.name.text else nil
		local member = f.index.text
		if owner == "table" and member == "find" then
			note(node, "linear search", "Require hit/miss and reuse inputs; compare scan with direct/indexed lookup including construction and updates")
		elseif owner == "table" and member == "sort" then
			local costly = false
			local comparator = lib.nodes(node.arguments)[2]
			if comparator and comparator.tag == "function" then
				local cv = visitor.create()
				cv.visitExprFunction = function() return false end
				cv.visitExprCall = function() costly = true return true end
				visitor.visitBlock(comparator.body, cv)
			end
			note(node, if costly then "sort with comparator calls" else "full sort",
				if costly then "Require result count and update rate; compare cached sort keys including extraction and maintenance"
				else "Require result count and update rate; compare full sort, maintained order, and bounded selection")
		elseif (owner == "buffer" and (member == "fromstring" or member == "tostring"))
			or (owner == "string" and (member == "pack" or member == "unpack"))
			or (f.accessor.text == ":" and codecs[member]) then
			note(node, "encoding/hash/conversion call", "Require receiver and consuming path; measure codec CPU, copies/peak memory, and actual persisted/transmitted bytes")
		end
		return true
	end
	v.visitExprIndexExpr = function(node)
		local key = node.index
		if key.tag == "call" or (key.tag == "binary" and key.operator.text == "..") then
			note(key, "computed lookup key", "Require identity/lifetime and reuse; compare cached keys, dense IDs, or collision-safe hashes including key construction")
		end
		return true
	end
	-- A nested loop is visited on its own, and a function made in a loop may run elsewhere.
	local function skip() return false end
	local function checkLoop(stat)
		local lv = visitor.create()
		lv.visitExprFunction = skip
		lv.visitStatFor, lv.visitStatForIn, lv.visitStatWhile, lv.visitStatRepeat = skip, skip, skip, skip
		lv.visitStatBlock = function(block)
			for _, run in wordRuns(block) do
				table.insert(out, lib.violation(name, run.node.location,
					run.count .. " neighboring buffer." .. run.member .. " calls in a loop", PACKING[run.member], sourcepath))
			end
			return true
		end
		visitor.visitBlock(stat.body, lv)
		return true
	end
	v.visitStatFor, v.visitStatForIn, v.visitStatWhile, v.visitStatRepeat = checkLoop, checkLoop, checkLoop, checkLoop
	visitor.visitBlock(ast, v)
	return out
end

return table.freeze({ name = name, lint = lint })
