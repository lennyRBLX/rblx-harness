-- Advisory: typeof assertions on typed values need a trust-boundary reason.
local lib = require("../stylelib")
local name = "WRIT56"

local function typed(annotation)
	if not annotation or annotation.tag == "typeof" then
		return false
	elseif annotation.tag == "reference" then
		return annotation.name.text ~= "any" and annotation.name.text ~= "unknown"
	elseif annotation.tag == "group" then
		return typed(annotation.type)
	elseif annotation.tag == "union" then
		for _, pair in annotation.types do
			if pair.node.tag ~= "optional" and not typed(pair.node) then
				return false
			end
		end
	end
	return true
end

local function lint(ast, sourcepath)
	local out = {}
	local function check(node)
		node = lib.unwrap(node)
		if node.tag == "binary" then
			check(node.lhsOperand)
			check(node.rhsOperand)
		elseif node.tag == "unary" then
			check(node.operand)
		elseif lib.globalCall(node) == "typeof" then
			local arg = node.arguments[1]
			local decl = arg and lib.binding(lib.unwrap(arg.node))
			if decl and typed(decl.annotation) then
				table.insert(out, lib.violation(name, node.location, "typeof assertion on typed " .. decl.name.text,
					"check the trust boundary and use unknown for untrusted input", sourcepath))
			end
		end
	end
	lib.walk(ast, {
		visitExprCall = function(call)
			if lib.globalCall(call) == "assert" and call.arguments[1] then
				check(call.arguments[1].node)
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
