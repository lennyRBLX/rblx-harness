-- Advisory: adjacent same-return guards may share an elseif.
local lib = require("../stylelib")
local name = "WRIT54"

local function returnValue(stat, source)
	if not lib.guard(stat) or #stat.elseifs > 0 then
		return nil
	end
	local first = stat.thenBlock.statements[1]
	if first.tag == "return" then
		local values = {}
		for _, pair in first.expressions do
			local value = pair.node
			if not lib.scalar(value) and value.tag ~= "nil" and value.tag ~= "local" then
				return nil
			end
			table.insert(values, lib.raw(source, value.location))
		end
		return table.concat(values, ",")
	end
	return nil
end

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local out = {}
	lib.walk(ast, {
		visitStatBlock = function(block)
			local previous
			for _, stat in block.statements do
				local current = returnValue(stat, source)
				if current ~= nil and current == previous then
					table.insert(out, lib.violation(name, stat.location, "adjacent guards return the same values",
						"consider combining the guards with elseif", sourcepath))
				end
				previous = current
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
