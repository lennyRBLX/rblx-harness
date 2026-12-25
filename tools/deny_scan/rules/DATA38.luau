-- DATA38: literal codec mistakes, unrounded integer writes, and shifts that lose every bit.
-- Computed bounds/schema need boundary review.
local visitor = require("@std/syntax/visitor")
local lib = require("../../style_assess/stylelib")
local numberLiteral = require("../lib").numberLiteral
local name = "DATA38"

-- Operators that carry a fraction through from an operand. `/` makes one and `//` rounds.
local CARRIES = { ["+"] = true, ["-"] = true, ["*"] = true, ["%"] = true, ["^"] = true, ["and"] = true, ["or"] = true }
local MATH = { clamp = true, min = true, max = true, abs = true }

-- The part of a value that can hold an unrounded fraction. A call to any other function is
-- clear, because it may round.
local function fraction(node)
	node = lib.unwrap(node)
	if node == nil then
		return nil
	elseif node.tag == "number" then
		local n = numberLiteral(node)
		return if n and n % 1 ~= 0 then node else nil
	elseif node.tag == "unary" then
		return if node.operator.text == "-" then fraction(node.operand) else nil
	elseif node.tag == "binary" then
		if node.operator.text == "/" then
			return node
		end
		return if CARRIES[node.operator.text] then fraction(node.lhsOperand) or fraction(node.rhsOperand) else nil
	elseif node.tag == "conditional" then
		local found = fraction(node.thenExpr) or fraction(node.elseExpr)
		for _, branch in node.elseifs do
			found = found or fraction(branch.thenExpr)
		end
		return found
	elseif node.tag == "call" and node.func.tag == "indexname" then
		local owner = node.func.expression
		if lib.global(owner, "bit32") or lib.global(owner, "math") and MATH[node.func.index.text] then
			for _, arg in lib.nodes(node.arguments) do
				local found = fraction(arg)
				if found then
					return found
				end
			end
		end
	end
	return nil
end

-- What a field of `width` bits keeps of an out-of-range integer.
local function stored(n, width, signed)
	local low = n % 2 ^ width
	return if signed and low >= 2 ^ (width - 1) then low - 2 ^ width else low
end

local function lint(ast, sourcepath, context)
	local out = {}
	local function note(node, subject, remedy)
		table.insert(out, lib.violation(name, node.location, subject, remedy, sourcepath))
	end
	-- `kind` names the codec and `truncated` is the remedy for a fractional literal.
	local function checkValue(value, kind, width, signed, truncated)
		local n = numberLiteral(value)
		if n == nil then
			if fraction(value) then
				note(value, kind .. " codec drops a fraction", "round with math.round, math.floor or //, then clamp, before writing")
			end
			return
		end
		local low = if signed then -(2 ^ (width - 1)) else 0
		local high = if signed then 2 ^ (width - 1) - 1 else 2 ^ width - 1
		if n % 1 ~= 0 then
			note(value, kind .. " codec truncates literal", truncated)
		elseif n < low or n > high then
			note(value, kind .. " codec wraps literal",
				string.format("%.0f is stored as %.0f; clamp to %.0f..%.0f before writing", n, stored(n, width, signed), low, high))
		end
	end
	local v = visitor.create()
	v.visitExprCall = function(node)
		local f = node.func
		if f.tag ~= "indexname" or f.expression.tag ~= "global" then
			return true
		end
		local args = lib.nodes(node.arguments)
		local member = f.index.text
		if f.expression.name.text == "bit32" and (member == "lshift" or member == "rshift") then
			local shift = numberLiteral(args[2])
			if shift and shift >= 32 then
				note(args[2], "bit32." .. member .. " by 32 or more gives 0", "split the record across two u32 words")
			end
		end
		if f.expression.name.text ~= "buffer" then
			return true
		end
		local value = args[if member == "writebits" then 4 else 3]
		if member:match("^write[ui]%d+$") or member == "writef32" or member == "writebits" then
			if value and value.tag == "indexname" and value.index.text == "UserId" then
				note(value, "lossy UserId encoding", "use f64 or a lossless string/ID mapping")
			end
		end
		if member == "readbits" or member == "writebits" then
			local width = numberLiteral(args[3])
			if width and (width < 0 or width > 32 or width % 1 ~= 0) then
				note(args[3], "invalid bit count", "Require integer bit count in 0..32")
			elseif member == "writebits" and (width or numberLiteral(value) == nil) then
				checkValue(value, "bit", width, false, "Require explicit truncation policy or a fitting unsigned value")
			end
		end
		local signed, bits = member:match("^write([ui])(%d+)$")
		if bits == "8" or bits == "16" or bits == "32" then
			checkValue(value, "integer", tonumber(bits), signed == "i", "validate range and integrality before encoding")
		end
		return true
	end
	visitor.visitBlock(ast, v)
	return out
end

return table.freeze({ name = name, lint = lint })
