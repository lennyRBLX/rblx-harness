-- __HarnessRemnants: counts of each needle left in one script's stored source and editor draft.
-- Studio's multi_edit replace_all can leave matches behind while reporting success.
local ScriptEditorService = game:GetService("ScriptEditorService")

local function count(text: string, needle: string): number
	local total, start = 0, 1
	while true do
		local first, last = string.find(text, needle, start, true)
		if not first then
			return total
		end
		total += 1
		start = (last :: number) + 1
	end
end

local target, cause = resolve(Request.path)
if not target or not SCRIPT_CLASSES[target.ClassName] then
	return reply(HttpService:JSONEncode({ missing = cause or "not-a-script" }))
end
local stored = (target :: any).Source
local ok, draft = pcall(ScriptEditorService.GetEditorSource, ScriptEditorService, target)
local rows = {}
for index, needle in Request.needles do
	rows[index] = { stored = count(stored, needle), editor = if ok then count(draft, needle) else nil }
end
return reply(HttpService:JSONEncode({ counts = rows }))
