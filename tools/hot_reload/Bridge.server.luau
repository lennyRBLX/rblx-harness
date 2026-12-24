-- Hot reload bridge: patches, undoes and calls live modules in a playtest, runs
-- probe modules, lists GUI targets and watches instances.
const OWNER_ATTRIBUTE = "HarnessHotReloadSession"
const REQUEST_ATTRIBUTE = "RequestId"
const REVISION_ATTRIBUTE = "Revision"
const SESSION_ATTRIBUTE = "Session"
const MESSAGE_ATTRIBUTE = "Message"
const STATUS_ATTRIBUTE = "Status"
const SIDE_ATTRIBUTE = "Side"
const GENERATION_LIMIT = 24
const WATCHDOG_SECONDS = 8
const CALL_LIMIT = 24

const RunService = game:GetService("RunService")

const GuiTargets = require(script.Parent.GuiTargets)
const PatchCore = require(script.Parent.PatchCore)
const Calls = require(script.Parent.Calls)
const Watch = require(script.Parent.Watch)

const root = script.Parent
const command = root.Command
const records = {}
const retained = {}
const calls = {}
const callOrder = {}
const probes = {}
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

local function forget()
	while #callOrder > CALL_LIMIT do
		const oldest = callOrder[1]
		if calls[oldest].Status == "Running" then
			break
		end

		table.remove(callOrder, 1)
		calls[oldest] = nil
		if probes[oldest] then
			probes[oldest]:Destroy()
			probes[oldest] = nil
		end
	end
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
	const call = { RequestId = request.RequestId, Status = "Running", Count = 0, Values = {} }
	calls[request.RequestId] = call
	table.insert(callOrder, request.RequestId)
	-- A probe module lives in the bridge folder as long as its call record.
	if target.Parent == root then
		probes[request.RequestId] = target
	end

	forget()
	task.spawn(function()
		Calls.Run(call, request, function()
			const loaded, live = pcall(function()
				return require(target)
			end)
			const cause = if loaded then nil else Calls.LoadErrorAsync(target.Name)
			return loaded, if cause then `{target:GetFullName()}:{cause}` else live
		end)
	end)
	return table.clone(call)
end

local function result(request)
	const call = calls[request.RequestId]
	assert(call, "Unknown call RequestId")
	return table.clone(call)
end

local function status(request)
	const state = {
		Status = root:GetAttribute(STATUS_ATTRIBUTE),
		Message = root:GetAttribute(MESSAGE_ATTRIBUTE),
		RequestId = root:GetAttribute(REQUEST_ATTRIBUTE),
		RetainedCandidates = #retained,
		CandidateLimit = GENERATION_LIMIT,
		Side = side(),
	}
	if request.Target then
		const record = records[request.Target]
		state.Revision = if record then record.Revision else 0
		state.CanUndo = if record then record.CanUndo else false
		state.Mode = if record then record.Mode else nil
		state.Source = if record then record.Source else nil
		return state
	end

	state.Session = root:GetAttribute(SESSION_ATTRIBUTE)
	state.Pending = busy
	state.Faulted = faulted
	state.Targets = {}
	for target, record in records do
		table.insert(state.Targets, {
			Path = target:GetFullName(),
			Mode = record.Mode,
			Revision = record.Revision,
			CanUndo = record.CanUndo,
		})
	end

	state.RunningCalls = {}
	for _, requestId in callOrder do
		if calls[requestId].Status == "Running" then
			table.insert(state.RunningCalls, requestId)
		end
	end

	return state
end

local function watch(request)
	if request.Target then
		return Watch.Start(request.Target, request)
	elseif request.Stop then
		Watch.Stop()
	end

	return Watch.Read(request.Since, request.Limit)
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
	elseif request.Action == "Gui" then
		return GuiTargets.List(request)
	elseif request.Action == "Watch" then
		return watch(request)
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

root.Destroying:Connect(Watch.Stop)
setAttribute(SIDE_ATTRIBUTE, side())
setAttribute(STATUS_ATTRIBUTE, "Ready")
