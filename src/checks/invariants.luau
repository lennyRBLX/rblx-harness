-- __HarnessInvariants: read-only state checks after a round. For each check it reports whether
-- the path resolves and, by kind, the instance's Enabled value or its descendant count.
local rows = table.create(#Request.checks)
for index, item in Request.checks do
	local target, cause = resolve(item.path)
	local row = { found = cause or "present" }
	if target and item.kind == "enabled" then
		local ok, value = pcall(function()
			return (target :: any).Enabled
		end)
		if ok and type(value) == "boolean" then
			row.value = value
		end
	elseif target and item.kind == "count" then
		local total = 0
		for _, node in target:GetDescendants() do
			if item.class == nil or node:IsA(item.class) then
				total += 1
			end
		end
		row.value = total
	end
	rows[index] = row
end
return reply(HttpService:JSONEncode({ rows = rows }))
