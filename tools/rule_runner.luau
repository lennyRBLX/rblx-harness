-- Loads a rule family and runs it over one parsed source. Style runs report every style
-- correctness, replication and performance families match `lute lint`, including its
-- lute-lint-ignore, lute-lint-report and lute-lint-global-ignore comment directives.
local fs = require("@std/fs")
local path = require("@std/path")
local syntax = require("@std/syntax")
local triviaUtils = require("@std/syntax/utils/trivia")
local visitor = require("@std/syntax/visitor")
local lib = require("./style_assess/stylelib")
local specNegation = require("./style_assess/rules/WRIT61")

local runner = {}

local function isRule(rule)
	return typeof(rule) == "table" and typeof(rule.name) == "string" and typeof(rule.lint) == "function"
end

-- Rules of `tool` (a folder under tools/), sorted by name. `toolsDirectory` is the absolute
-- tools folder used to list the rules.
function runner.load(toolsDirectory, tool)
	local directory = path.join(path.parse(toolsDirectory), path.parse(tool), path.parse("rules"))
	local rules = {}
	for _, entry in fs.listDirectory(path.format(directory)) do
		local name = entry.name:match("^(.+)%.luau$")
		local module = nil
		if entry.type == "file" and name then
			module = "./" .. tool .. "/rules/" .. name
		elseif entry.type == "dir" and fs.exists(path.format(path.join(directory, path.parse(entry.name), path.parse("init.luau")))) then
			module = "./" .. tool .. "/rules/" .. entry.name
		end
		if module then
			local rule = require(module)
			if isRule(rule) then
				table.insert(rules, rule)
			end
		end
	end
	table.sort(rules, function(a, b)
		return a.name < b.name
	end)
	return rules
end

local function position(line, column)
	return { line = line - 1, character = column - 1 }
end

function runner.diagnostic(code, message, loc)
	return {
		code = code,
		message = message,
		range = {
			start = position(loc.beginLine, loc.beginColumn),
			["end"] = position(loc.endLine, loc.endColumn),
		},
	}
end

-- Parses `text` and remembers its source for the style helpers. Returns the root block, or
-- nil and the parse error.
function runner.parse(text)
	local ok, parsed = pcall(syntax.parse, text)
	if not ok then
		return nil, tostring(parsed)
	end
	lib.remember(parsed.root, lib.source(text, parsed.root, parsed.eof))
	return parsed.root
end

local function context(config, rule)
	local settings = (config.ruleconfigs or {})[rule.name] or {}
	return { globals = config.globals or {}, options = settings.options or {} }
end

local function active(config, rule)
	local settings = (config.ruleconfigs or {})[rule.name] or {}
	return not settings.off
end

-- Style diagnostics for one source. `root` is nil when the parse
-- failed with `parseError`.
function runner.style(rules, config, root, parseError, text, sourcepath)
	if root == nil then
		local findings, other = specNegation.parseFailures(parseError, text, sourcepath)
		local diagnostics = {}
		for _, finding in findings do
			table.insert(diagnostics, runner.diagnostic(finding.lintname, finding.message, finding.location))
		end
		if other then
			local line, column = parseError:match("%((%d+), (%d+)%)")
			local reason = parseError:match(":%s*\n[^\n]*:%s*([^\n]+)") or "invalid Luau syntax"
			table.insert(diagnostics, runner.diagnostic("parse", reason:gsub("|", "/"),
				lib.at((tonumber(line) or 0) + 1, (tonumber(column) or 0) + 1)))
		end
		return diagnostics
	end
	local diagnostics = {}
	for _, rule in rules do
		if active(config, rule) then
			for _, finding in rule.lint(root, sourcepath, context(config, rule)) do
				table.insert(diagnostics, runner.diagnostic(rule.name, finding.message, finding.location))
			end
		end
	end
	return diagnostics
end

local function parseDirectives(node)
	local directives = {}
	for _, trivia in triviaUtils.leftmostTrivia(node) do
		if trivia.tag == "blockcomment" or trivia.tag == "comment" then
			for rule in trivia.text:gmatch("lute%-lint%-ignore%((.+)%)") do
				directives[rule] = true
			end
			for rule in trivia.text:gmatch("lute%-lint%-report%((.+)%)") do
				directives[rule] = false
			end
		end
	end
	return directives
end

local function cachedDirectives(node, cache)
	local directives = cache[node]
	if directives == nil then
		directives = parseDirectives(node)
		if node.kind == "stat" and node.tag == "block" then
			-- Block directives apply to the first statement only.
			cache[node] = {}
			cache[node.statements[1]] = directives
		end
		cache[node] = directives
	end
	return directives
end

local function suppressed(violation, root, cache, globalIgnores)
	local result = globalIgnores[violation.lintname] == true
	local function visit(node)
		if syntax.span.subsumes(violation.location, node.location) then
			local directives = cachedDirectives(node, cache)
			if directives[violation.lintname] ~= nil then
				result = directives[violation.lintname]
			end
			return false
		end
		if not syntax.span.subsumes(node.location, violation.location) then
			return false
		end
		local directives = cachedDirectives(node, cache)
		if node.kind == "stat" and node.tag == "block" then
			return true
		end
		if directives[violation.lintname] ~= nil then
			result = directives[violation.lintname]
		end
		return true
	end
	visitor.visitBlock(root, visitor.create(visit))
	return result
end

-- Diagnostics for one source as `lute lint` reports them, or nil and the failure `lute lint`
-- prints for a parse error or a rule error.
function runner.lute(rules, config, root, parseError, label, sourcepath)
	if root == nil then
		return nil, `Error linting file '{label}': {parseError}`
	end
	local globalIgnores = {}
	for _, trivia in triviaUtils.leftmostTrivia(root) do
		if trivia.tag == "blockcomment" or trivia.tag == "comment" then
			for rule in trivia.text:gmatch("lute%-lint%-global%-ignore%((.+)%)") do
				globalIgnores[rule] = true
			end
		end
	end
	local diagnostics = {}
	local failures = {}
	local cache = {}
	for _, rule in rules do
		if active(config, rule) then
			local ok, result = pcall(rule.lint, root, sourcepath, context(config, rule))
			if ok then
				for _, violation in result do
					if not suppressed(violation, root, cache, globalIgnores) then
						local diagnostic = runner.diagnostic(violation.lintname, violation.message, violation.location)
						diagnostic.severity = violation.severity
						table.insert(diagnostics, diagnostic)
					end
				end
			else
				table.insert(failures, `Error applying lint rule '{rule.name}': {result}`)
			end
		end
	end
	if #failures > 0 then
		return nil, table.concat(failures, "\n")
	end
	return diagnostics
end

return runner
