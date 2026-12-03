-- Advisory: history, changelog entries, and attribution in comments.
local lib = require("../stylelib")
local name = "WRIT57"
local HISTORY = {
	"we used to", "this used to", "previously", "formerly", "originally", "old implementation",
	"changed from", "removed in", "added in", "last updated", "changelog", "written by", "authored by",
}

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local out = {}
	for _, comment in source.comments do
		local text = comment.text:lower()
		local history = text:match("%f[%d]%d%d%d%d[-/]%d%d[-/]%d%d%f[%D]") or text:match("@author%f[%A]")
		for _, phrase in HISTORY do
			history = history or text:match("%f[%a]" .. phrase .. "%f[%A]")
		end
		if history then
			table.insert(out, lib.violation(name, comment.location, "history wording in comment",
				"describe the current reason and put history in the change log", sourcepath))
		end
	end
	return out
end

return { name = name, lint = lint }
