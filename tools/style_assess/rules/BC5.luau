-- Tabs and casing for local bindings, types, and module fields.
local lib = require("../stylelib")
local name = "BC5"
local SETS = { XY = true, XYZ = true, RGB = true, RGBA = true, UV = true, HSV = true }

local function acronym(text)
	for letters, nextChar in text:gmatch("(%u%u+)(%l?)") do
		local word = if nextChar == "" then letters else letters:sub(1, -2)
		if #word > 1 and not SETS[word] then
			return word
		end
	end
	return nil
end

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local module, literal = lib.module(ast, bindings)
	local returned = lib.returned(ast)
	local exported = lib.binding(returned)
	local exportedValue = lib.resolve(returned, bindings)
	local groups = lib.header(ast, bindings, source)
	local out = {}
	local function report(location, subject, remedy, reference)
		table.insert(out, lib.violation(name, location, subject, remedy, sourcepath, reference or "names"))
	end
	local function casing(token, check, remedy)
		if not check(token.text) then
			report(token.location, token.text, remedy)
		elseif acronym(token.text) then
			report(token.location, token.text, "case acronyms as words")
		end
	end
	local function field(token, isFunction)
		local key = token.text
		if isFunction then
			casing(token, function(text)
				return lib.camel(text) or lib.pascal(text)
			end, "use PascalCase for public methods and lowerCamelCase for internal methods")
		elseif lib.pascal(key) then
			casing(token, lib.pascal, "use PascalCase for public fields")
		elseif not (key:match("^__") and lib.camel(key:sub(3))) then
			report(token.location, key, "prefix private module fields with __ and use lowerCamelCase", "module-table")
		elseif acronym(key) then
			report(token.location, key, "case acronyms as words")
		end
	end
	if exported and exportedValue and exportedValue.tag == "function" then
		local basename = lib.pathString(sourcepath):match("([^/]+)%.luau?$")
		if basename and basename ~= "init" and basename ~= exported.name.text then
			report(exported.name.location, exported.name.text, "name the file after its exported function")
		end
	end
	for i, line in source.lines do
		local indent = line:match("^([ \t]*)%S")
		if not source.protected[i] and indent and indent:find(" ", 1, true) then
			report(lib.at(i, 1), "space indent", "indent with tabs", "indent-and-line-limits")
		end
	end
	for decl, entry in bindings do
		local key = decl.name.text
		local group = groups[entry.stat]
		if (entry.stat and entry.stat.tag == "local" and lib.constant(entry))
			or group == 3 or group == 4 or key == "_" then
			continue
		end
		local pascal = group == 2 or group == 5 or key == "Player" and group == nil
		casing(decl.name, function(text)
			return if pascal then lib.pascal(text) else lib.camel((text:gsub("^_", "")))
		end, if pascal then "use PascalCase for dependencies" else "use lowerCamelCase for local bindings")
	end
	if literal then
		for _, entry in literal.entries do
			if entry.kind == "record" then
				local value = lib.resolve(entry.value, bindings)
				field(entry.key, value and value.tag == "function")
			end
		end
	end
	local function checkMember(head, value)
		local key = lib.member(head)
		if module and key and lib.binding(head.expression) == module then
			value = lib.resolve(value, bindings)
			local token = if head.tag == "indexname" then head.index else head.index.token
			field(token, value and value.tag == "function")
		end
	end
	lib.walk(ast, {
		visitStatTypeAlias = function(stat)
			casing(stat.name, lib.pascal, "use PascalCase for types")
		end,
		visitStatTypeFunction = function(stat)
			casing(stat.name, lib.pascal, "use PascalCase for types")
		end,
		visitStatFunction = function(stat)
			checkMember(stat.name, stat.func)
		end,
		visitStatAssign = function(stat)
			for i, pair in stat.variables do
				checkMember(pair.node, lib.value(stat, i))
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
