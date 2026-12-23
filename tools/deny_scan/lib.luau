-- shared helpers for the deny_scan lint rules. Rules read the CST, never raw
-- bytes — a denied name in a comment is token trivia and one in a string is a
-- CstExprConstantString value, and neither is a name node.
-- Path scoping matches instance paths, ClassName and RunContext (see ../rule_scope).
local scope = require("../rule_scope")
local syntax = require("../style_assess/stylelib")

local lib = {}

lib.scope = scope
lib.inPaths = scope.inPaths

type Block = typeof(require("@std/syntax").parse("").root)

-- Match inline and locally bound callbacks once per body, even across multiple connections.
function lib.phaseBodies(ast: Block, phases: { [string]: boolean }): { [Block]: string }
	local bindings = syntax.bindings(ast)
	local bodies = {}
	syntax.walk(ast, {
		visitExprCall = function(call)
			local method, head = syntax.methodCall(call)
			local phase, argument
			if method == "Connect" or method == "ConnectParallel" or method == "Once" then
				phase = syntax.member(syntax.resolve(head.expression, bindings))
				argument = call.arguments[1]
			elseif method == "BindToRenderStep" then
				phase = method
				argument = call.arguments[3]
			end
			if argument and phases[phase] then
				local fn = syntax.resolve(argument.node, bindings)
				if fn and fn.tag == "function" then bodies[fn.body] = phase end
			end
		end,
	})
	return bodies
end

function lib.inList(value, list)
	if list == nil then
		return false
	end
	for _, v in list do
		if v == value then
			return true
		end
	end
	return false
end

function lib.violation(name, location, subject, remedy, sourcepath)
	return {
		lintname = name,
		location = location,
		message = subject .. "|" .. remedy,
		severity = "warning",
		sourcepath = sourcepath,
	}
end

function lib.stringValue(node)
	-- token.text on a string constant is the CONTENT, quotes excluded —
	-- measured; a sub(2, -2) here chops real characters
	if node == nil or node.tag ~= "string" then
		return nil
	end
	return node.token.text
end

return lib
