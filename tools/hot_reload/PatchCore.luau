-- Pure checks and swaps the hot reload bridge applies to live module exports.
const PAIR_LIMIT = 64

const SUPPORTED = {
	["function"] = true,
	string = true,
	number = true,
	boolean = true,
	Vector2 = true,
	Vector3 = true,
	CFrame = true,
	Color3 = true,
	EnumItem = true,
	UDim = true,
	UDim2 = true,
	NumberRange = true,
}

type Change = { Key: string, Before: unknown, After: unknown }
type Pair = { Find: string, Replace: string }
type Export = { [string]: unknown }

const m = {}

-- privates
local function checkExport(export: Export)
	if type(export) ~= "table" then
		error("Module must return a table", 2)
	elseif table.isfrozen(export) then
		error("Frozen exports need a project-specific adapter", 2)
	elseif getmetatable(export) ~= nil then
		error("Metatable exports need a project-specific adapter", 2)
	end

	for key, value in export do
		const valueType = typeof(value)
		if type(key) ~= "string" then
			error("Only named exports are supported", 2)
		elseif valueType == "number" and value ~= value then
			error("NaN exports cannot be compared for undo", 2)
		elseif not SUPPORTED[valueType] then
			error(`Export {key} has unsupported type {valueType}; use an adapter`, 2)
		end
	end
end

-- publics
-- A copy of a flat export table, after checking that every export is supported.
function m.Snapshot(export: Export): Export
	checkExport(export)
	return table.clone(export)
end

-- Whether the export table holds exactly the snapshot's keys and values.
function m.Matches(export: Export, snapshot: Export): boolean
	for key, value in export do
		if snapshot[key] ~= value then
			return false
		end
	end

	for key, value in snapshot do
		if export[key] ~= value then
			return false
		end
	end

	return true
end

-- Replace every export in place and return the tables before and after.
function m.Replace(export: Export, replacement: Export, expected: Export?): (Export, Export)
	checkExport(export)
	checkExport(replacement)
	if expected and not m.Matches(export, expected) then
		error("Exports changed since the last reload; refusing overwrite", 2)
	end

	const before = table.clone(export)
	const after = table.clone(replacement)
	table.clear(export)
	for key, value in after do
		export[key] = value
	end

	return before, after
end

-- Apply find-and-replace pairs in order; each Find must match exactly once in
-- the current text.
function m.ApplyPairs(source: string, pairs: { Pair }): string
	if type(source) ~= "string" then
		error("Live source must be a string", 2)
	elseif type(pairs) ~= "table" or #pairs == 0 or #pairs > PAIR_LIMIT then
		error(`Provide 1-{PAIR_LIMIT} find-and-replace pairs`, 2)
	end

	local text = source
	for index, pair in pairs do
		const find, replace = pair.Find, pair.Replace
		if type(find) ~= "string" or #find == 0 or type(replace) ~= "string" then
			error(`Pair {index} needs nonempty Find and string Replace`, 2)
		end

		const first = string.find(text, find, 1, true)
		if not first then
			error(`Pair {index} matches zero times; refusing patch`, 2)
		elseif string.find(text, find, first + 1, true) then
			error(`Pair {index} matches several times; refusing patch`, 2)
		end

		text = string.sub(text, 1, first - 1) .. replace .. string.sub(text, first + #find)
	end

	return text
end

-- Rebind the candidate's functions onto the live singleton; state fields stay
-- as they are.
function m.Rebind(live: Export, fresh: Export): { Change }
	if type(live) ~= "table" or type(fresh) ~= "table" then
		error("Singleton modules must return tables", 2)
	elseif table.isfrozen(live) then
		error("Frozen singletons need a project-specific adapter", 2)
	end

	const changes = {}
	for key, value in fresh do
		if type(value) ~= "function" then
			continue
		end

		const current = rawget(live, key)
		if current ~= nil and type(current) ~= "function" then
			error(`Field {key} holds live state; refusing to replace it with a function`, 2)
		elseif current ~= value then
			table.insert(changes, { Key = key, Before = current, After = value })
		end
	end

	for _, change in changes do
		rawset(live, change.Key, change.After)
	end

	return changes
end

-- Whether every rebound function is still the one the last patch bound.
function m.Bound(live: Export, changes: { Change }): boolean
	for _, change in changes do
		if rawget(live, change.Key) ~= change.After then
			return false
		end
	end

	return true
end

-- Put back the functions a rebind replaced.
function m.Restore(live: Export, changes: { Change }): ()
	if not m.Bound(live, changes) then
		error("Functions changed outside the reloader; refusing undo", 2)
	end

	for _, change in changes do
		rawset(live, change.Key, change.Before)
	end
end

return m
