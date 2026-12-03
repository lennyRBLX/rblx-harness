-- Joins strings with a separator.
local m = {}

-- Returns the parts joined by separator.
function m.Join(parts, separator)
	return table.concat(parts, separator)
end

-- Splits text on a separator.
function m.Split(text: string, separator: string): { string }
	return string.split(text, separator)
end

return m
