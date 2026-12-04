-- Apply staged style repairs to Studio sources served on loopback and post the repaired texts
-- back; each result parses, keeps binding keywords and literals, and is idempotent.
-- Usage: lute run fix_pass.luau --loopback http://127.0.0.1:<port>/<token>
--   GET <url>/input returns {"texts": [...]}; POST <url>/output receives
--   {"results": [{"text": ..., "changed": [ids]} or {"error": ...}]} in input order.
local json = require("@std/json")
local net = require("@std/net")
local syntax = require("@std/syntax")
local lib = require("./stylelib")

local fixes = {
	{ "WRIT36", require("./autofix/WRIT36") },
	{ "WRIT37", require("./autofix/WRIT37") },
	{ "WRIT40", require("./autofix/WRIT40") },
	{ "WRIT43", require("./autofix/WRIT43") },
	{ "WRIT14", require("./autofix/WRIT14") },
	{ "WRIT15", require("./autofix/WRIT15") },
	{ "WRIT22", require("./autofix/WRIT22") },
	{ "WRIT12", require("./autofix/WRIT12") },
	{ "BC5", require("./autofix/BC5") },
}

local function apply(text, edits)
	table.sort(edits, function(a, b)
		return a.from < b.from or a.from == b.from and a.to < b.to
	end)
	local parts, offset = {}, 1
	for _, edit in edits do
		assert(edit.from >= offset and edit.to >= edit.from and edit.to <= #text + 1, "invalid or overlapping style edits")
		table.insert(parts, text:sub(offset, edit.from - 1))
		table.insert(parts, edit.text)
		offset = edit.to
	end
	table.insert(parts, text:sub(offset))
	return table.concat(parts)
end

local function bindingKeywords(source)
	local out = {}
	for _, token in source.tokens do
		if token.text == "local" then
			table.insert(out, lib.raw(source, token.location))
		end
	end
	return table.concat(out, "\n")
end

local function literalBytes(source)
	local out = {}
	for _, location in source.literals do
		local text = lib.raw(source, location)
		table.insert(out, #text .. ":" .. text)
	end
	return table.concat(out)
end

local function pipeline(text)
	local parsed = syntax.parse(text)
	local source = lib.source(text, parsed.root, parsed.eof)
	local keywords = bindingKeywords(source)
	local changed = {}
	for _, fix in fixes do
		local id, transform = fix[1], fix[2]
		local edits = transform(parsed.root, source)
		if #edits > 0 then
			local updated = apply(text, edits)
			if updated ~= text then
				text = updated
				parsed = syntax.parse(text)
				local nextSource = lib.source(text, parsed.root, parsed.eof)
				assert(bindingKeywords(nextSource) == keywords, "style repair changed a binding keyword")
				assert(id == "WRIT22" or literalBytes(nextSource) == literalBytes(source), "style repair changed a string literal")
				source = nextSource
				table.insert(changed, id)
			end
		end
	end
	return text, changed
end

local ARGS = { ... }
local LOOPBACK = if ARGS[2] == "--loopback" then ARGS[3] else nil
assert(LOOPBACK, "usage: lute run fix_pass.luau --loopback <url>")
local response = net.request(LOOPBACK .. "/input")
assert(response.ok, "loopback input unavailable")
local input = json.deserialize(response.body) :: any

local results = {}
for index, text in input.texts do
	local ok, formatted, changed = pcall(function()
		local formatted, changed = pipeline(text)
		assert(pipeline(formatted) == formatted, "style repair is not idempotent")
		table.sort(changed)
		return formatted, changed
	end)
	results[index] = if ok then { text = formatted, changed = changed } else { error = tostring(formatted) }
end
local posted = net.request(LOOPBACK .. "/output", { method = "POST", body = json.serialize({ results = results }) })
assert(posted.ok, "loopback output refused")
print("fix_pass|posted")
