local PatchCore = {}

local function CheckExport(Export)
	assert(type(Export) == "table", "Module must return a table")
	assert(not table.isfrozen(Export), "Frozen exports need a project-specific adapter")
	assert(getmetatable(Export) == nil, "Metatable exports need a project-specific adapter")

	for Key, Value in Export do
		assert(type(Key) == "string", "Only named exports are supported")
		local ValueType = typeof(Value)
		assert(ValueType ~= "number" or Value == Value, "NaN exports cannot be compared for undo")
		assert(
			ValueType == "function"
				or ValueType == "string"
				or ValueType == "number"
				or ValueType == "boolean"
				or ValueType == "Vector2"
				or ValueType == "Vector3"
				or ValueType == "CFrame"
				or ValueType == "Color3"
				or ValueType == "EnumItem"
				or ValueType == "UDim"
				or ValueType == "UDim2"
				or ValueType == "NumberRange",
			"Export " .. Key .. " has unsupported type " .. ValueType .. "; use an adapter"
		)
	end
end

function PatchCore.Snapshot(Export)
	CheckExport(Export)
	return table.clone(Export)
end

function PatchCore.Matches(Export, Snapshot)
	for Key, Value in Export do
		if Snapshot[Key] ~= Value then
			return false
		end
	end

	for Key, Value in Snapshot do
		if Export[Key] ~= Value then
			return false
		end
	end

	return true
end

function PatchCore.Replace(Export, Replacement, Expected)
	CheckExport(Export)
	CheckExport(Replacement)

	if Expected then
		assert(
			PatchCore.Matches(Export, Expected),
			"Exports changed since the last reload; refusing overwrite"
		)
	end

	local Before = table.clone(Export)
	local After = table.clone(Replacement)

	for Key in Export do
		Export[Key] = nil
	end

	for Key, Value in After do
		Export[Key] = Value
	end

	return Before, After
end

-- Apply find-and-replace pairs in order; each Find must match exactly once in the current text.
function PatchCore.ApplyPairs(Source, Pairs)
	assert(type(Source) == "string", "Live source must be a string")
	assert(type(Pairs) == "table" and #Pairs > 0 and #Pairs <= 64, "Provide 1-64 find-and-replace pairs")
	local Text = Source

	for Index, Pair in Pairs do
		local Find, Replace = Pair.Find, Pair.Replace
		assert(
			type(Find) == "string" and #Find > 0 and type(Replace) == "string",
			"Pair " .. Index .. " needs nonempty Find and string Replace"
		)
		local First = string.find(Text, Find, 1, true)
		assert(First, "Pair " .. Index .. " matches zero times; refusing patch")
		assert(
			not string.find(Text, Find, First + 1, true),
			"Pair " .. Index .. " matches several times; refusing patch"
		)
		Text = string.sub(Text, 1, First - 1) .. Replace .. string.sub(Text, First + #Find)
	end

	return Text
end

-- Rebind the candidate's functions onto the live singleton; state fields stay as they are.
function PatchCore.Rebind(Live, Fresh)
	assert(type(Live) == "table" and type(Fresh) == "table", "Singleton modules must return tables")
	assert(not table.isfrozen(Live), "Frozen singletons need a project-specific adapter")
	local Changes = {}

	for Key, Value in Fresh do
		if type(Value) == "function" then
			local Current = rawget(Live, Key)
			assert(
				Current == nil or type(Current) == "function",
				"Field " .. tostring(Key) .. " holds live state; refusing to replace it with a function"
			)
			if Current ~= Value then
				table.insert(Changes, { Key = Key, Before = Current, After = Value })
			end
		end
	end

	for _, Change in Changes do
		rawset(Live, Change.Key, Change.After)
	end

	return Changes
end

-- Whether every rebound function is still the one the last patch bound.
function PatchCore.Bound(Live, Changes)
	for _, Change in Changes do
		if rawget(Live, Change.Key) ~= Change.After then
			return false
		end
	end

	return true
end

-- Put back the functions a rebind replaced.
function PatchCore.Restore(Live, Changes)
	assert(PatchCore.Bound(Live, Changes), "Functions changed outside the reloader; refusing undo")

	for _, Change in Changes do
		rawset(Live, Change.Key, Change.Before)
	end
end

return PatchCore
