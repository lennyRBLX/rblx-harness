-- WRIT67: every public function of a harness-owned module annotates each parameter and its
-- return. The language server infers types but does not report missing annotations.
local lib = require("../../style_assess/stylelib")
local name = "WRIT67"

local function moduleName(sourcepath)
	if typeof(sourcepath) == "table" and sourcepath.name then
		return sourcepath.name
	end
	return "module"
end

local function lint(ast, sourcepath)
	local out = {}
	local module = moduleName(sourcepath)
	for func, entry in lib.functions(ast, lib.bindings(ast)) do
		if entry.public then
			local typed = func.returnAnnotation ~= nil and not (func.vararg and not func.varargAnnotation)
			for _, pair in func.parameters do
				typed = typed and pair.node.annotation ~= nil
			end
			if not typed then
				local member = entry.token and entry.token.text
				local qualified = if member then module .. (if func.self then ":" else ".") .. member else module
				table.insert(out, lib.violation(name, func.functionKeyword.location,
					"public function is untyped: " .. qualified,
					"annotate every parameter and the return", sourcepath))
			end
		end
	end
	table.sort(out, function(a, b)
		return a.location.beginLine < b.location.beginLine
	end)
	return out
end

return table.freeze({ name = name, lint = lint })
