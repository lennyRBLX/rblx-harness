-- __HarnessLineCount: the line count of one script's editor source. Only the count leaves Studio.
local ScriptEditorService = game:GetService("ScriptEditorService")

local target, cause = resolve(Request.path)
if not target or not SCRIPT_CLASSES[target.ClassName] then
	return reply(HttpService:JSONEncode({ missing = cause or "not-a-script" }))
end
local ok, text = pcall(ScriptEditorService.GetEditorSource, ScriptEditorService, target)
if not ok then
	text = (target :: any).Source
end
local _, breaks = string.gsub(text, "\n", "")
local lines = if text == "" then 0 elseif string.sub(text, -1) == "\n" then breaks else breaks + 1
return reply(HttpService:JSONEncode({ lines = lines }))
