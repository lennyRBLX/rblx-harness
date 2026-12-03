local flow = require("../flow")

local name = "OPT24"

local function lint(ast, sourcepath)
	return flow.lint(ast, sourcepath, "microprofiler", false, name)
end

return table.freeze({ name = name, lint = lint })
