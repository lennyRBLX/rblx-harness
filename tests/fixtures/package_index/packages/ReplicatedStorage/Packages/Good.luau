--!strict
-- Rounds numbers to a fixed step.
local m = {}

-- Returns value rounded to the nearest multiple of step.
function m.Round(value: number, step: number): number
	return math.round(value / step) * step
end

return m
