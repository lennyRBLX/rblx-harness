local rule = require("../rules/WRIT15")

return function(_, source)
	return rule.changes(source)
end
