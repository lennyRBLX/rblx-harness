-- Line comments only, with executable Luau removed.
local syntax = require("@std/syntax")
local lib = require("../stylelib")
local name = "WRIT50"

local function code(text)
	local ok, parsed = pcall(syntax.parse, text)
	return ok and #parsed.root.statements > 0
end

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local out = {}
	local pending = {}
	local function report(comment, subject, remedy, reference)
		table.insert(out, lib.violation(name, comment.location, subject, remedy, sourcepath, reference or "unused-code"))
	end
	local function flush()
		if #pending > 1 then
			local lines, reported = {}, false
			for _, row in pending do
				table.insert(lines, row.text)
				reported = reported or row.reported
			end
			if not reported and code(table.concat(lines, "\n")) then
				report(pending[1].comment, "commented-out Luau statements", "remove the commented code")
			end
		end
		table.clear(pending)
	end
	for _, comment in source.comments do
		if comment.tag == "blockcomment" then
			flush()
			report(comment, "block comment", "use -- line comments", "comments")
		else
			local text = comment.text:match("^%-%-%s*(.*)$")
			if text then
				local previous = pending[#pending]
				if previous and previous.comment.location.beginLine + 1 ~= comment.location.beginLine then
					flush()
				end
				local reported = code(text)
				if reported then
					report(comment, "commented-out Luau statement", "remove the commented code")
				end
				table.insert(pending, { text = text, comment = comment, reported = reported })
			end
		end
	end
	flush()
	return out
end

return { name = name, lint = lint }
