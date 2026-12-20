-- Hot reload bridge: patches, undoes and calls live modules in a playtest.
const OWNER_ATTRIBUTE = "HarnessHotReloadSession"
const REQUEST_ATTRIBUTE = "RequestId"
const REVISION_ATTRIBUTE = "Revision"
const SESSION_ATTRIBUTE = "Session"
const MESSAGE_ATTRIBUTE = "Message"
const STATUS_ATTRIBUTE = "Status"
const SIDE_ATTRIBUTE = "Side"
const GENERATION_LIMIT = 24
const WATCHDOG_SECONDS = 8
const DESCRIBE_DEPTH = 4
const ENTRY_LIMIT = 64
const CALL_LIMIT = 24

const RunService = game:GetService("RunService")

const PatchCore = require(script.Parent.PatchCore)

const root = script.Parent
const command = root.Command
const records = {}
const retained = {}
const calls = {}
const callOrder = {}
local busy = false
local faulted = false

if not RunService:IsStudio() or not RunService:IsRunning() then
	error("Hot reload is for Studio playtests only", 2)
end

-- privates
local function setAttribute(name, value)
	const ok, err = pcall(root.SetAttribute, root, name, value)
	if not ok then
		error(err, 0)
	end
end

local function report(requestId, status, message)
	setAttribute(REQUEST_ATTRIBUTE, requestId)
	setAttribute(MESSAGE_ATTRIBUTE, message)
	setAttribute(STATUS_ATTRIBUTE, status)
end

local function side()
	return if RunService:IsServer() then "Server" else "Client"
end

local function patchSingleton(request, target, record, revision)
	const current = require(target)
	if record then
		assert(current == record.Export, "Module export identity changed")
		assert(
			PatchCore.Bound(current, record.Changes),
			"Functions changed outside the reloader"
		)
	end

	const base = if record then record.Source else request.BaseSource
	const text = PatchCore.ApplyPairs(base, request.Pairs)
	assert(text == request.PatchedSource, "Candidate source differs from the pair result")
	const fresh = require(request.Candidate)
	assert(fresh ~= current, "Candidate returned the original module; no reload performed")
	const changes = PatchCore.Rebind(current, fresh)
	const nextRevision = revision + 1
	records[target] = {
		Mode = "Singleton",
		Export = current,
		Changes = changes,
		Source = text,
		PreviousSource = base,
		Revision = nextRevision,
		CanUndo = true,
	}
	setAttribute(REVISION_ATTRIBUTE, nextRevision)
	return `Rebound {#changes} functions on {target:GetFullName()} at revision {nextRevision}`
end

local function patchFlat(request, target, record, revision)
	const current = require(target)
	const expected = PatchCore.Snapshot(current)
	if record then
		assert(current == record.Export, "Module export identity changed")
		assert(
			PatchCore.Matches(current, record.After),
			"Exports changed outside the reloader"
		)
	end

	const fresh = require(request.Candidate)
	assert(fresh ~= current, "Candidate returned the original module; no reload performed")
	const previous = if record then record.After else expected
	const before, after = PatchCore.Replace(current, fresh, previous)
	const nextRevision = revision + 1
	records[target] = {
		Mode = "Flat",
		Export = current,
		Before = before,
		After = after,
		Revision = nextRevision,
		CanUndo = true,
	}
	setAttribute(REVISION_ATTRIBUTE, nextRevision)
	return `Updated {target:GetFullName()} to revision {nextRevision}`
end

local function patch(request)
	const target = request.Target
	const candidate = request.Candidate
	assert(
		typeof(target) == "Instance" and target:IsA("ModuleScript"),
		"Target must be a ModuleScript"
	)
	assert(
		typeof(candidate) == "Instance" and candidate:IsA("ModuleScript"),
		"Candidate must be a ModuleScript"
	)
	assert(target ~= candidate and target:IsDescendantOf(game), "Target must be a live module")
	assert(candidate.Parent == target.Parent, "Candidate must preserve the target's parent")
	assert(
		candidate:GetAttribute(OWNER_ATTRIBUTE) == root:GetAttribute(SESSION_ATTRIBUTE),
		"Unowned candidate"
	)
	for _, descendant in candidate:GetDescendants() do
		assert(not descendant:IsA("BaseScript"), "Candidates cannot contain executable scripts")
	end

	const record = records[target]
	const revision = if record then record.Revision else 0
	const mode = request.Mode or "Flat"
	assert(request.ExpectedRevision == revision, "Stale reload revision")
	assert(mode == "Flat" or mode == "Singleton", "Unknown patch mode")
	assert(not record or record.Mode == mode, "Target was patched in another mode")
	if mode == "Singleton" then
		return patchSingleton(request, target, record, revision)
	end

	return patchFlat(request, target, record, revision)
end

local function undo(request)
	const record = records[request.Target]
	assert(record and record.CanUndo, "No undo available for this module")
	assert(request.ExpectedRevision == record.Revision, "Stale undo revision")
	local message = "Restored exports; runtime source text is unchanged"
	if record.Mode == "Singleton" then
		PatchCore.Restore(record.Export, record.Changes)
		record.Changes = {}
		record.Source = record.PreviousSource
		message = "Restored previous functions; state fields kept"
	else
		PatchCore.Replace(record.Export, record.Before, record.After)
		record.After = table.clone(record.Before)
		record.Before = nil
	end

	record.CanUndo = false
	record.Revision += 1
	setAttribute(REVISION_ATTRIBUTE, record.Revision)
	return message
end

-- A copy of a call result that crosses a BindableFunction: Instances become
-- their full names, other engine values their text, and tables stop at a depth
-- and size.
local function describe(value, depth)
	const kind = typeof(value)
	if kind == "nil" or kind == "boolean" or kind == "string" then
		return value
	elseif kind == "number" then
		return if value == value and math.abs(value) ~= math.huge then value else tostring(value)
	elseif kind == "Instance" then
		return { Instance = value:GetFullName(), ClassName = value.ClassName }
	elseif kind ~= "table" then
		return `{kind} {tostring(value)}`
	elseif depth <= 0 then
		return "table"
	end

	const out = {}
	local count = 0
	for key, item in value do
		count += 1
		if count > ENTRY_LIMIT then
			out.__truncated = true
			break
		end

		out[tostring(key)] = describe(item, depth - 1)
	end

	return out
end

local function forget()
	while #callOrder > CALL_LIMIT do
		const oldest = callOrder[1]
		if calls[oldest].Status == "Running" then
			break
		end

		table.remove(callOrder, 1)
		calls[oldest] = nil
	end
end

local function finish(call, results)
	if not results[1] then
		call.Status = "Failed"
		call.Message = tostring(results[2])
		return
	end

	call.Count = results.n - 1
	for index = 2, results.n do
		call.Values[tostring(index - 1)] = describe(results[index], DESCRIBE_DEPTH)
	end

	call.Status = "Returned"
end

local function invoke(request)
	const target = request.Target
	assert(
		typeof(target) == "Instance" and target:IsA("ModuleScript"),
		"Target must be a ModuleScript"
	)
	assert(target:IsDescendantOf(game), "Target must be a live module")
	assert(type(request.Member) == "string" and request.Member ~= "", "Member is required")
	assert(calls[request.RequestId] == nil, "RequestId is already in use")
	assert(
		type(request.Args) == "table" and type(request.ArgCount) == "number",
		"Args are required"
	)
	const args = table.create(request.ArgCount)
	for index = 1, request.ArgCount do
		args[index] = request.Args[tostring(index)]
	end

	const call = { RequestId = request.RequestId, Status = "Running", Count = 0, Values = {} }
	calls[request.RequestId] = call
	table.insert(callOrder, request.RequestId)
	forget()
	task.spawn(function()
		finish(call, table.pack(pcall(function()
			const live = require(target)
			const member = if type(live) == "table" then live[request.Member] else nil
			if type(member) ~= "function" then
				error(`{request.Member} is not a function of {target:GetFullName()}`, 2)
			elseif request.Method then
				return member(live, table.unpack(args, 1, request.ArgCount))
			end

			return member(table.unpack(args, 1, request.ArgCount))
		end)))
	end)
	return table.clone(call)
end

local function result(request)
	const call = calls[request.RequestId]
	assert(call, "Unknown call RequestId")
	return table.clone(call)
end

local function status(request)
	const record = records[request.Target]
	return {
		Status = root:GetAttribute(STATUS_ATTRIBUTE),
		Message = root:GetAttribute(MESSAGE_ATTRIBUTE),
		RequestId = root:GetAttribute(REQUEST_ATTRIBUTE),
		Revision = if record then record.Revision else 0,
		CanUndo = if record then record.CanUndo else false,
		Mode = if record then record.Mode else nil,
		Source = if record then record.Source else nil,
		RetainedCandidates = #retained,
		CandidateLimit = GENERATION_LIMIT,
		Side = side(),
	}
end

local function mutate(request)
	if request.Action == "Patch" then
		assert(#retained < GENERATION_LIMIT, "Session generation limit reached")
		assert(typeof(request.Candidate) == "Instance", "Candidate is required")
		assert(
			request.Candidate:GetAttribute(OWNER_ATTRIBUTE) == request.Session,
			"Unowned candidate"
		)
	end

	busy = true
	report(request.RequestId, "Pending", request.Action)
	local finished = false
	const worker = task.defer(function()
		if request.Action == "Patch" and typeof(request.Candidate) == "Instance" then
			table.insert(retained, request.Candidate)
		end

		const success, message = pcall(if request.Action == "Patch" then patch else undo, request)
		finished = true
		busy = false
		report(request.RequestId, if success then "Applied" else "Failed", tostring(message))
	end)
	task.delay(WATCHDOG_SECONDS, function()
		if finished then
			return
		end

		faulted = true
		busy = false
		pcall(task.cancel, worker)
		report(
			request.RequestId,
			"TimedOut",
			"Module yielded too long; no further reloads in this session"
		)
	end)
	return { Accepted = true, RequestId = request.RequestId }
end

command.OnInvoke = function(request)
	assert(type(request) == "table", "Request must be a table")
	assert(request.Session == root:GetAttribute(SESSION_ATTRIBUTE), "Wrong session")
	if request.Action == "Status" then
		return status(request)
	elseif request.Action == "Result" then
		return result(request)
	end

	assert(not faulted, "A request timed out; this bridge requires a new playtest")
	assert(not busy, "A reload is already in progress")
	assert(type(request.RequestId) == "string", "RequestId is required")
	if request.Action == "Invoke" then
		return invoke(request)
	end

	assert(request.Action == "Patch" or request.Action == "Undo", "Unknown action")
	return mutate(request)
end

setAttribute(SIDE_ATTRIBUTE, side())
setAttribute(STATUS_ATTRIBUTE, "Ready")
