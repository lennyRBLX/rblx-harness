-- WRIT66: a harness-owned module opens with a one-sentence header comment.
local header = require("../header")
local lib = require("../../style_assess/stylelib")
local name = "WRIT66"

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	if header.text(source.text) then
		return {}
	end
	return {
		lib.violation(name, lib.at(1, 1), "module header is absent",
			"start with a one-sentence `--` comment", sourcepath),
	}
end

return table.freeze({ name = name, lint = lint })
