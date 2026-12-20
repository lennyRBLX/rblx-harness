-- Instance-tree tools (shared.__HarnessTree holds serialized models between calls):
-- `attributes` counts attribute names under roots, `backup` clones instances into a labelled
-- backup folder, `backups` lists one label's copies, `serialize`, `page` and `clear` carry a
-- script-free model out in base64 pages. No op returns script text.
local RunService = game:GetService("RunService")

local CONTAINER = "HarnessBackups"
local BACKUP_ATTRIBUTE = "HarnessBackup"
local SOURCE_ATTRIBUTE = "HarnessSource"
local SLOT_SECONDS = 900

local slots = shared.__HarnessTree or {}
shared.__HarnessTree = slots

local function encode(value: any): string
	return reply(HttpService:JSONEncode(value))
end

local function isBackup(instance: Instance): boolean
	return instance:GetAttribute(BACKUP_ATTRIBUTE) == true
end

local function scriptCount(root: Instance): (number, string?)
	local count, first = 0, nil
	if root:IsA("LuaSourceContainer") then
		count, first = 1, instancePath(root)
	end
	for _, item in root:GetDescendants() do
		if item:IsA("LuaSourceContainer") then
			count += 1
			first = first or instancePath(item)
		end
	end
	return count, first
end

local function backupContainer(create: boolean): (Instance?, string?)
	local storage = game:GetService("ServerStorage")
	local found = nil
	for _, child in storage:GetChildren() do
		if child.Name == CONTAINER then
			if found then
				return nil, "ambiguous"
			end
			found = child
		end
	end
	if not found and create then
		found = Instance.new("Folder")
		found.Name = CONTAINER
	end
	return found, nil
end

if Request.op == "attributes" then
	local names, roots, instances = {}, {}, 0
	local function visit(instance: Instance)
		if isBackup(instance) then
			return
		end
		instances += 1
		for name, value in instance:GetAttributes() do
			local entry = names[name]
			if not entry then
				entry = { count = 0, types = {}, example = instancePath(instance) }
				names[name] = entry
			end
			entry.count += 1
			entry.types[typeof(value)] = true
		end
		for _, child in instance:GetChildren() do
			visit(child)
		end
	end
	for _, path in Request.roots do
		local root, cause = resolve(path)
		table.insert(roots, { path = path, status = if root then "present" else cause })
		if root then
			visit(root)
		end
	end
	local rows = {}
	for name, entry in names do
		local types = {}
		for kind in entry.types do
			table.insert(types, kind)
		end
		table.sort(types)
		table.insert(rows, { name = name, count = entry.count, types = types, example = entry.example })
	end
	return encode({ roots = roots, names = rows, instances = instances })
elseif Request.op == "backups" then
	local container, cause = backupContainer(false)
	local label = if container then container:FindFirstChild(Request.label) else nil
	if not container or not label or not isBackup(label) then
		return encode({ status = if cause then cause else "missing" })
	end
	local copies = {}
	for _, child in label:GetChildren() do
		table.insert(copies, {
			name = child.Name,
			class = child.ClassName,
			path = instancePath(child),
			source = child:GetAttribute(SOURCE_ATTRIBUTE),
		})
	end
	return encode({ status = "present", path = instancePath(label), copies = copies })
elseif Request.op == "backup" then
	if RunService:IsRunning() then
		return encode({ status = "refused", reason = "not-edit" })
	end
	local sources, seen = {}, {}
	for _, path in Request.paths do
		local target, cause = resolve(path)
		if not target then
			return encode({ status = "refused", reason = "path-" .. tostring(cause), path = path })
		end
		if seen[target.Name] then
			return encode({ status = "refused", reason = "duplicate-name", path = path })
		end
		seen[target.Name] = true
		table.insert(sources, { path = path, instance = target })
	end
	local container, cause = backupContainer(true)
	if not container then
		return encode({ status = "refused", reason = "container-" .. tostring(cause) })
	end
	if container:FindFirstChild(Request.label) then
		return encode({ status = "refused", reason = "label-exists", path = instancePath(container) .. "/" .. Request.label })
	end
	local label = Instance.new("Folder")
	label.Name = Request.label
	label:SetAttribute(BACKUP_ATTRIBUTE, true)
	label:SetAttribute("HarnessCreated", Request.created)
	local copies = {}
	for _, source in sources do
		local copy = source.instance:Clone()
		if not copy then
			label:Destroy()
			return encode({ status = "refused", reason = "not-archivable", path = source.path })
		end
		copy:SetAttribute(SOURCE_ATTRIBUTE, source.path)
		copy.Parent = label
		table.insert(copies, { source = source.path, name = copy.Name, scripts = (scriptCount(copy)) })
	end
	local created = container.Parent == nil
	local ok, failure = pcall(function()
		if created then
			container.Parent = game:GetService("ServerStorage")
		end
		label.Parent = container
	end)
	if not ok then
		label:Destroy()
		if created then
			container:Destroy()
		end
		return encode({ status = "refused", reason = "parent", detail = tostring(failure) })
	end
	return encode({ status = "saved", path = instancePath(label), copies = copies })
elseif Request.op == "serialize" then
	local target, cause = resolve(Request.path)
	if not target then
		return encode({ status = "refused", reason = "path-" .. tostring(cause) })
	end
	local count, first = scriptCount(target)
	if count > 0 then
		return encode({ status = "refused", reason = "holds-scripts", scripts = count, first = first })
	end
	local SerializationService = game:GetService("SerializationService")
	local ok, bytes = pcall(SerializationService.SerializeInstancesAsync, SerializationService, { target })
	if not ok then
		return encode({ status = "refused", reason = "serialize", detail = tostring(bytes) })
	end
	local now = os.clock()
	for key, old in slots do
		if now - old.Created > SLOT_SECONDS then
			slots[key] = nil
		end
	end
	slots[Request.id] = { Created = now, Bytes = bytes }
	return encode({ status = "serialized", bytes = buffer.len(bytes), instances = #target:GetDescendants() + 1 })
elseif Request.op == "page" then
	local slot = slots[Request.id]
	assert(slot, "studio-tree-expired: the model slot is gone; pull again")
	local bytes = slot.Bytes
	local alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
	local stop = math.min(Request.offset + Request.size, buffer.len(bytes))
	local out = {}
	for index = Request.offset, stop - 1, 3 do
		local a = buffer.readu8(bytes, index)
		local b = if index + 1 < stop then buffer.readu8(bytes, index + 1) else 0
		local c = if index + 2 < stop then buffer.readu8(bytes, index + 2) else 0
		local value = a * 65536 + b * 256 + c
		local d1 = value // 262144 + 1
		local d2 = (value // 4096) % 64 + 1
		local d3 = (value // 64) % 64 + 1
		local d4 = value % 64 + 1
		local text = string.sub(alphabet, d1, d1) .. string.sub(alphabet, d2, d2)
		text ..= if index + 1 < stop then string.sub(alphabet, d3, d3) else "="
		text ..= if index + 2 < stop then string.sub(alphabet, d4, d4) else "="
		table.insert(out, text)
	end
	return encode({ offset = Request.offset, next = stop, data = table.concat(out) })
elseif Request.op == "clear" then
	slots[Request.id] = nil
	if next(slots) == nil then
		shared.__HarnessTree = nil
	end
	return encode({ cleared = true })
end
error("studio-tree-op: unknown op " .. tostring(Request.op))
