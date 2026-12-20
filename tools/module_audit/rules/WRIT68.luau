-- WRIT68: a public function of a harness-owned module names `any` in a parameter or return
-- type. Advisory: `any` turns off checking where a narrower type or `unknown` keeps it.
local visitor = require("@std/syntax/visitor")
local lib = require("../../style_assess/stylelib")
local name = "WRIT68"

local function moduleName(sourcepath)
	if typeof(sourcepath) == "table" and sourcepath.name then
		return sourcepath.name
	end
	return "module"
end

-- Whether a type annotation or type pack names `any`.
local function namesAny(annotation)
	if annotation == nil then
		return false
	end
	local found = false
	local v = visitor.create()
	v.visitTypeReference = function(node)
		if not node.prefix and node.name.text == "any" then
			found = true
		end
		return true
	end
	if annotation.kind == "typepack" then
		visitor.visitTypePack(annotation, v)
	else
		visitor.visitType(annotation, v)
	end
	return found
end

local function lint(ast, sourcepath)
	local out = {}
	local module = moduleName(sourcepath)
	for func, entry in lib.functions(ast, lib.bindings(ast)) do
		if entry.public then
			local loose = namesAny(func.returnAnnotation) or namesAny(func.varargAnnotation)
			for _, pair in func.parameters do
				loose = loose or namesAny(pair.node.annotation)
			end
			if loose then
				local member = entry.token and entry.token.text
				local qualified = if member then module .. (if func.self then ":" else ".") .. member else module
				table.insert(out, lib.violation(name, func.functionKeyword.location,
					"public function type names any: " .. qualified,
					"use a narrower type, or unknown for input to narrow", sourcepath))
			end
		end
	end
	table.sort(out, function(a, b)
		return a.location.beginLine < b.location.beginLine
	end)
	return out
end

return table.freeze({ name = name, lint = lint })
