-- Weighted random picks from dictionaries and arrays.
local Rand = Random.new()

type Weighted = { Chance: number, [any]: any }

return {
	-- Returns a key picked with probability proportional to its weight.
	Dictionary = function(self: any, list: { [any]: number }, r: Random?): any
		local total = 0
		for _, weight in pairs(list) do
			total += weight
		end

		local value = (r or Rand):NextNumber(0, total)
		local cumulative = 0
		
		for key, weight in pairs(list) do
			cumulative += weight
			
			if value <= cumulative then
				return key
			end
		end

		return nil
	end,

	-- Returns an item picked by its Chance field, and its index.
	Array = function(self: any, list: { Weighted }, r: Random?): (Weighted?, number?)
		local total = 0
		for _, item in ipairs(list) do
			total += item.Chance
		end

		local value = (r or Rand):NextNumber(0, total)
		local cumulative = 0
		
		for index, item in ipairs(list) do
			cumulative += item.Chance
			
			if value <= cumulative then
				return item, index
			end
		end

		return nil, nil
	end
}