-- Batch script writes: `stage` keeps text parts in `shared.__HarnessWrite[id]`, `commit` checks
-- every digest, writes all entries (script updates, script and Folder creates, then attribute
-- sets, then attribute removals under roots) and restores every original on any failure,
-- `readback` reports current digests, and `clear` drops staged text.
local ScriptEditorService = game:GetService("ScriptEditorService")
local RunService = game:GetService("RunService")

local staged = shared.__HarnessWrite or {}
shared.__HarnessWrite = staged

local function editorSource(target: LuaSourceContainer, fallback: string): string
	local ok, source = pcall(ScriptEditorService.GetEditorSource, ScriptEditorService, target)
	return if ok and type(source) == "string" then source else fallback
end

local function write(target: LuaSourceContainer, text: string)
	ScriptEditorService:UpdateSourceAsync(target, function()
		return text
	end)
	if (target :: any).Source ~= text then
		(target :: any).Source = text
	end
end

local function outcome(path: string, status: string, current: string?): string
	return "{" .. '"path":' .. quote(path) .. ',"status":' .. quote(status)
		.. ',"digest":' .. (if current then quote(current) else "null") .. "}"
end

local function finish(status: string, reason: string?, outcomes: { string }): string
	return reply('{"status":' .. quote(status) .. ',"reason":' .. (if reason then quote(reason) else "null")
		.. ',"entries":[' .. table.concat(outcomes, ",") .. "]}")
end

if Request.op == "stage" then
	local current = staged[Request.id] or { Created = os.clock(), Parts = {} }
	staged[Request.id] = current
	local parts = current.Parts[Request.key] or {}
	current.Parts[Request.key] = parts
	parts[Request.index] = Request.chunk
	return reply(string.format('{"staged":%d}', #parts))
elseif Request.op == "clear" then
	staged[Request.id] = nil
	return reply('{"cleared":true}')
elseif Request.op == "readback" then
	local outcomes = {}
	for _, path in Request.paths do
		local target, cause = resolve(path)
		if target and SCRIPT_CLASSES[target.ClassName] then
			table.insert(outcomes, outcome(path, "present", digest((target :: any).Source)))
		elseif target and target.ClassName == "Folder" then
			table.insert(outcomes, outcome(path, "folder", nil))
		else
			table.insert(outcomes, outcome(path, cause or "not-script", nil))
		end
	end
	return finish("readback", nil, outcomes)
elseif Request.op ~= "commit" then
	error("studio-write-op: unknown op " .. tostring(Request.op))
end

local parts = staged[Request.id]
staged[Request.id] = nil
if RunService:IsRunning() then
	return finish("refused", "studio-write-running: select stopped Edit", {})
end

local plans, outcomes, refused, claimed, planned = {}, {}, false, {}, {}
for _, entry in Request.entries do
	local text = entry.text
	if entry.staged then
		local chunks = parts and parts.Parts[entry.staged]
		text = if chunks then table.concat(chunks) else nil
	end
	local plan = { entry = entry, text = text }
	local status, current = "ready", nil
	if type(text) ~= "string" or digest(text) ~= entry.digest then
		status = "stage-incomplete"
	elseif entry.create then
		local parent, cause = resolve(entry.create.parent)
		local parentPlan = if parent then nil else planned[entry.create.parent]
		if not parent and not parentPlan then
			status = "parent-" .. tostring(cause)
		elseif not SCRIPT_CLASSES[entry.create.class] and entry.create.class ~= "Folder" then
			status = "bad-class"
		elseif entry.create.class == "Folder" and text ~= "" then
			status = "bad-class"
		elseif parent and parent:FindFirstChild(entry.create.name) then
			status = "exists"
		end
		plan.parent = parent
		plan.parentPlan = parentPlan
		planned[entry.path] = plan
	else
		local target, cause = resolve(entry.path)
		if not target then
			status = tostring(cause)
		elseif not SCRIPT_CLASSES[target.ClassName] then
			status = "not-script"
		else
			local source = (target :: any).Source
			current = digest(source)
			if current ~= entry.expected then
				status = "digest-mismatch"
			elseif editorSource(target :: LuaSourceContainer, source) ~= source then
				status = "editor-draft-differs"
			elseif claimed[target] then
				status = "duplicate"
			end
			claimed[target] = true
			plan.target = target
			plan.original = source
		end
	end
	refused = refused or status ~= "ready"
	table.insert(plans, plan)
	table.insert(outcomes, outcome(entry.path, status, current))
end
local ATTRIBUTE_TYPES = { boolean = true, string = true, number = true }
local attributeSets = {}
for _, request in Request.attributes or {} do
	local status = "ready"
	local target, cause = resolve(request.path)
	local targetPlan = if target then nil else planned[request.path]
	if not target and not targetPlan then
		status = "attribute-target-" .. tostring(cause)
	elseif not ATTRIBUTE_TYPES[type(request.value)] then
		status = "attribute-bad-value"
	end
	refused = refused or status ~= "ready"
	table.insert(attributeSets, { request = request, target = target, targetPlan = targetPlan })
	table.insert(outcomes, outcome(request.path, status, nil))
end
local removals = {}
for _, request in Request.removals or {} do
	local status = "ready"
	local root, cause = resolve(request.path)
	if not root then
		status = "removal-root-" .. tostring(cause)
	end
	refused = refused or status ~= "ready"
	table.insert(removals, { request = request, root = root })
	table.insert(outcomes, outcome(request.path, status, nil))
end
if refused then
	return finish("refused", "studio-write-refused: nothing was written", outcomes)
end

local applied = {}
local ok, failure = pcall(function()
	for _, plan in plans do
		local entry = plan.entry
		local folder = entry.create and entry.create.class == "Folder"
		if entry.create then
			local instance: any = Instance.new(entry.create.class)
			instance.Name = entry.create.name
			if not folder then
				instance.Source = plan.text
			end
			table.insert(applied, { plan = plan, instance = instance })
			instance.Parent = plan.parent or plan.parentPlan.target
			plan.target = instance
		else
			table.insert(applied, { plan = plan, instance = plan.target })
			write(plan.target, plan.text)
		end
		if folder then
			if plan.target.Parent == nil or plan.target.ClassName ~= "Folder" then
				error("studio-write-readback: " .. entry.path .. " was not created")
			end
		else
			local stored = (plan.target :: any).Source
			if digest(stored) ~= entry.digest or editorSource(plan.target, stored) ~= stored then
				error("studio-write-readback: " .. entry.path .. " did not keep the new text")
			end
		end
	end
	for _, set in attributeSets do
		local target = set.target or set.targetPlan.target
		local name, value = set.request.name, set.request.value
		table.insert(applied, { attribute = set, instance = target, original = target:GetAttribute(name) })
		target:SetAttribute(name, value)
		if target:GetAttribute(name) ~= value then
			error("studio-write-readback: " .. set.request.path .. " did not keep attribute " .. name)
		end
	end
	for _, removal in removals do
		local function strip(item: Instance)
			if item:GetAttribute("HarnessBackup") == true then
				return
			end
			for _, name in removal.request.names do
				local original = item:GetAttribute(name)
				if original ~= nil then
					table.insert(applied, { removal = removal, instance = item, name = name, original = original })
					item:SetAttribute(name, nil)
					if item:GetAttribute(name) ~= nil then
						error("studio-write-readback: " .. removal.request.path .. " kept attribute " .. name)
					end
				end
			end
			for _, child in item:GetChildren() do
				strip(child)
			end
		end
		strip(removal.root)
	end
end)
outcomes = {}
if ok then
	for _, plan in plans do
		local status = if plan.entry.create then "created" else "written"
		local current = if SCRIPT_CLASSES[plan.target.ClassName] then digest((plan.target :: any).Source) else nil
		table.insert(outcomes, outcome(plan.entry.path, status, current))
	end
	for _, set in attributeSets do
		table.insert(outcomes, outcome(set.request.path, "attribute-set", nil))
	end
	for _, removal in removals do
		table.insert(outcomes, outcome(removal.request.path, "attributes-removed", nil))
	end
	return finish("committed", nil, outcomes)
end

local restoredAll = true
local restored = {}
for position = #applied, 1, -1 do
	local step = applied[position]
	local restoredOk = pcall(function()
		if step.removal then
			step.instance:SetAttribute(step.name, step.original)
			assert(step.instance:GetAttribute(step.name) == step.original, "attribute did not return")
		elseif step.attribute then
			step.instance:SetAttribute(step.attribute.request.name, step.original)
			assert(step.instance:GetAttribute(step.attribute.request.name) == step.original, "attribute did not return")
		elseif step.plan.entry.create then
			step.instance:Destroy()
			assert(step.instance.Parent == nil, "created instance is still parented")
		else
			write(step.instance, step.plan.original)
			assert((step.instance :: any).Source == step.plan.original, "original did not return")
		end
	end)
	restoredAll = restoredAll and restoredOk
	local key = step.plan or step.attribute or step.removal
	restored[key] = restoredOk and restored[key] ~= false
end
for _, plan in plans do
	local status, current = "untouched", nil
	if restored[plan] ~= nil then
		status = if restored[plan] then "restored" else "restore-failed"
	end
	if plan.target and not plan.entry.create then
		current = digest((plan.target :: any).Source)
	end
	table.insert(outcomes, outcome(plan.entry.path, status, current))
end
for _, set in attributeSets do
	local status = "untouched"
	if restored[set] ~= nil then
		status = if restored[set] then "restored" else "restore-failed"
	end
	table.insert(outcomes, outcome(set.request.path, status, nil))
end
for _, removal in removals do
	local status = "untouched"
	if restored[removal] ~= nil then
		status = if restored[removal] then "restored" else "restore-failed"
	end
	table.insert(outcomes, outcome(removal.request.path, status, nil))
end
return finish(if restoredAll then "rolled_back" else "rollback_failed", tostring(failure), outcomes)
