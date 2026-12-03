-- Advisory: Jest Roblox spells the negation modifier never.
local lib = require("../stylelib")
local name = "WRIT61"

local function finding(location, sourcepath)
	return lib.violation(name, location, "Jest .not modifier", "negate with .never", sourcepath)
end

local function lint(ast, sourcepath)
	local out = {}
	if not lib.specSubject(sourcepath) then
		return out
	end
	local bindings = lib.bindings(ast)
	local function check(node)
		if lib.member(node) ~= "not" then
			return
		end
		local receiver = lib.resolve(node.expression, bindings)
		while lib.member(receiver) do
			receiver = lib.resolve(receiver.expression, bindings)
		end
		local call = receiver and receiver.tag == "call" and lib.resolve(receiver.func, bindings)
		if call and (lib.global(call, "expect") or lib.member(call) == "expect") then
			table.insert(out, finding(node.location, sourcepath))
		end
	end
	lib.walk(ast, { visitExprIndexName = check, visitExprIndexExpr = check })
	return out
end

local function parseFailures(message, text, sourcepath)
	local out, other = {}, false
	if not lib.specSubject(sourcepath) then
		return out, true
	end
	local lines = string.split(text, "\n")
	for line, column, issue in message:gmatch("%((%d+), (%d+)%) %- %(%d+, %d+%): ([^\n]+)") do
		local row, col = tonumber(line) + 1, tonumber(column)
		local prefix = lines[row]:sub(1, col)
		if issue == "Expected identifier, got 'not'" and prefix:match("%.%s*$")
			and not prefix:match("%.%.%s*$") then
			table.insert(out, finding(lib.at(row, col + 1), sourcepath))
		else
			other = true
		end
	end
	return out, other or #out == 0
end

return { name = name, lint = lint, parseFailures = parseFailures }
