-- Instance probe (shared.__HarnessProbe is never set): reports the class and the harness
-- attributes of each requested path, plus the PlaceId. It reads no script text.
local NAMES = Request.names or { "HarnessManaged", "HarnessPlace", "HarnessPackage" }

local rows = {}
for _, path in Request.paths do
	local target, cause = resolve(path)
	if target then
		local attributes = {}
		for _, name in NAMES do
			local value = target:GetAttribute(name)
			if type(value) == "string" then
				table.insert(attributes, quote(name) .. ":" .. quote(value))
			elseif type(value) == "boolean" then
				table.insert(attributes, quote(name) .. ":" .. tostring(value))
			elseif type(value) == "number" and value == value and math.abs(value) < 2 ^ 53 then
				table.insert(attributes, quote(name) .. ":" .. string.format("%.17g", value))
			end
		end
		table.insert(rows, '{"path":' .. quote(path) .. ',"status":"present","class":' .. quote(target.ClassName)
			.. ',"attributes":{' .. table.concat(attributes, ",") .. "}}")
	else
		table.insert(rows, '{"path":' .. quote(path) .. ',"status":' .. quote(tostring(cause))
			.. ',"class":null,"attributes":{}}')
	end
end
return reply('{"place_id":' .. string.format("%d", game.PlaceId) .. ',"entries":[' .. table.concat(rows, ",") .. "]}")
