-- __HarnessReadSize: how much text a read of one script's editor source returns. `chars` counts
-- lines `Request.first` to `Request.last` (default: all) as Studio's script_read writes them,
-- `<number>→<line>`; `fits` is the last line up to which they hold at most `Request.limit`
-- characters, and `lines` counts the whole script. For a path that does not resolve, `dotted` is
-- the one script whose names, one of them holding a dot, join to `Request.dots`, outside
-- `HarnessBackup` subtrees. Only counts and paths leave Studio.
local ScriptEditorService = game:GetService("ScriptEditorService")

local function collect(parent: Instance, rest: string, hasDot: boolean, found: { Instance })
	for _, child in parent:GetChildren() do
		if child:GetAttribute("HarnessBackup") == true then
			continue
		end
		local name = child.Name
		local dot = hasDot or string.find(name, ".", 1, true) ~= nil
		if name == rest then
			if dot and SCRIPT_CLASSES[child.ClassName] then
				table.insert(found, child)
			end
		elseif string.sub(rest, 1, #name + 1) == name .. "." then
			collect(child, string.sub(rest, #name + 2), dot, found)
		end
	end
end

local target, cause = resolve(Request.path)
if not target or not SCRIPT_CLASSES[target.ClassName] then
	local found = {}
	if cause == "missing" then
		collect(game, Request.dots, false, found)
	end
	return reply(HttpService:JSONEncode({
		missing = cause or "not-a-script",
		dotted = if #found == 1 then instancePath(found[1]) else nil,
	}))
end
local ok, text = pcall(ScriptEditorService.GetEditorSource, ScriptEditorService, target)
if not ok then
	text = (target :: any).Source
end
local lines = if text == "" then {} else string.split(text, "\n")
if lines[#lines] == "" then
	table.remove(lines)
end
local first = Request.first or 1
local chars, fits = 0, first - 1
for number = first, math.min(Request.last or #lines, #lines) do
	local line = lines[number]
	-- The number, its arrow, the line and its break.
	chars += #tostring(number) + 1 + (utf8.len(line) or #line) + 1
	if chars <= Request.limit then
		fits = number
	end
end
return reply(HttpService:JSONEncode({ lines = #lines, chars = chars, fits = fits }))
