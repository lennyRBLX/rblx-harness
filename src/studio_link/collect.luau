-- Attribute values for the harness to save (shared.__HarnessCollect holds snapshots between
-- calls): `start` snapshots named attributes of one instance, or every attribute of it and its
-- descendants, `page` returns the values in base64 chunks with their length and digest, and
-- `clear` drops the snapshot.
local SLOT_SECONDS = 900
-- JSON around one chunk, beside its path and attribute name.
local ITEM_CHARACTERS = 256

local slots = shared.__HarnessCollect or {}
shared.__HarnessCollect = slots

local function encode(value: any): string
	return reply(HttpService:JSONEncode(value))
end

if Request.op == "start" then
	local root, cause = resolve(Request.path)
	if not root then
		return encode({ status = cause })
	end
	local rows, absent = {}, {}
	local function take(instance: Instance, name: string, value: any)
		local kind = typeof(value)
		table.insert(rows, {
			path = instancePath(instance),
			name = name,
			type = kind,
			text = if kind == "number" then string.format("%.17g", value) else tostring(value),
		})
	end
	if Request.names then
		for _, name in Request.names do
			local value = root:GetAttribute(name)
			if value == nil then
				table.insert(absent, name)
			else
				take(root, name, value)
			end
		end
	else
		local instances = root:GetDescendants()
		table.insert(instances, 1, root)
		for _, instance in instances do
			local attributes = instance:GetAttributes()
			local names = {}
			for name in attributes do
				table.insert(names, name)
			end
			table.sort(names)
			for _, name in names do
				take(instance, name, attributes[name])
			end
		end
	end
	local now = os.clock()
	for id, slot in slots do
		if now - slot.created > SLOT_SECONDS then
			slots[id] = nil
		end
	end
	slots[Request.id] = { created = now, rows = rows }
	return encode({ status = "started", count = #rows, absent = absent })
elseif Request.op == "page" then
	local slot = slots[Request.id]
	assert(slot, "studio-collect-expired: the snapshot is gone; collect again")
	local EncodingService = game:GetService("EncodingService")
	local rows = slot.rows
	local row, offset, left = Request.row, Request.offset, Request.budget
	local items = {}
	while row <= #rows do
		local current = rows[row]
		local around = ITEM_CHARACTERS + 2 * (#current.path + #current.name)
		if #items > 0 and left <= around then
			break
		end
		local size = math.min(#current.text - offset, math.max(left - around, 4) // 4 * 3)
		local item: any = { row = row, offset = offset, data = "" }
		if size > 0 then
			local chunk = buffer.fromstring(string.sub(current.text, offset + 1, offset + size))
			item.data = buffer.tostring(EncodingService:Base64Encode(chunk))
		end
		if offset == 0 then
			item.path = current.path
			item.name = current.name
			item.type = current.type
			item.bytes = #current.text
			item.digest = digest(current.text)
		end
		table.insert(items, item)
		left -= around + #item.data
		offset += size
		if offset < #current.text then
			break
		end
		row += 1
		offset = 0
	end
	return encode({ items = items, next = if row <= #rows then { row, offset } else nil })
elseif Request.op == "clear" then
	slots[Request.id] = nil
	if next(slots) == nil then
		shared.__HarnessCollect = nil
	end
	return encode({ cleared = true })
end
error("studio-collect-op: unknown op " .. tostring(Request.op))
