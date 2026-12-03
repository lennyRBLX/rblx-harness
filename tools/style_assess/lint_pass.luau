-- Use source spans directly, including EOF trivia and comment-only files.
local fs = require("@std/fs")
local json = require("@std/json")
local luau = require("@std/luau")
local path = require("@std/path")
local syntax = require("@std/syntax")
local lib = require("./stylelib")
local specNegation = require("./rules/WRIT61")

local args = { ... }
local directory = path.dirname(path.parse(args[1]))
local config = luau.loadModule(args[2]).lute.lint
local rules = {}
for _, entry in fs.listDirectory(path.format(path.join(directory, path.parse("rules")))) do
	local name = entry.name:match("^(%w+)%.luau$")
	if entry.type == "file" and name then
		table.insert(rules, require("./rules/" .. name))
	end
end
table.sort(rules, function(a, b)
	return a.name < b.name
end)

local function position(line, column)
	return { line = line - 1, character = column - 1 }
end

local function diagnostic(code, message, loc)
	return {
		code = code,
		message = message,
		range = {
			start = position(loc.beginLine, loc.beginColumn),
			["end"] = position(loc.endLine, loc.endColumn),
		},
	}
end

local function lint(file)
	local text = fs.readFileToString(file)
	local sourcepath = path.parse(file)
	local ok, parsed = pcall(syntax.parse, text)
	if not ok then
		local message = tostring(parsed)
		local findings, other = specNegation.parseFailures(message, text, sourcepath)
		local diagnostics = {}
		for _, finding in findings do
			table.insert(diagnostics, diagnostic(finding.lintname, finding.message, finding.location))
		end
		if other then
			local line, column = message:match("%((%d+), (%d+)%)")
			local reason = message:match(":%s*\n[^\n]*:%s*([^\n]+)") or "invalid Luau syntax"
			table.insert(diagnostics, diagnostic("parse", reason:gsub("|", "/"),
				lib.at((tonumber(line) or 0) + 1, (tonumber(column) or 0) + 1)))
		end
		return diagnostics
	end

	local root = parsed.root
	lib.remember(root, lib.source(text, root, parsed.eof))
	local findings = {}
	for _, rule in rules do
		local settings = (config.ruleconfigs or {})[rule.name] or {}
		for _, finding in rule.lint(root, sourcepath, { globals = config.globals, options = settings.options or {} }) do
			table.insert(findings, diagnostic(rule.name, finding.message, finding.location))
		end
	end
	return findings
end

local documents = {}
for i = 3, #args do
	local file = args[i]
	table.insert(documents, { uri = file, items = lint(file) })
end
print(json.serialize({ items = documents }))
