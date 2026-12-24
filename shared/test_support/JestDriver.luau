const NO_MESSAGE = "suite failed to run without a message; check that its modules compile"
const FAILURE_LIMIT = 32
const SOURCE_LIMIT = 128

const ScriptEditorService = game:GetService("ScriptEditorService")
const ReplicatedStorage = game:GetService("ReplicatedStorage")
const RunService = game:GetService("RunService")

const JestRunner = require(
	ReplicatedStorage.Packages._Index["roblox_jest-runner@3.21.0"]["jest-runner"]
)
const jest = require(ReplicatedStorage.Packages.jest)
const Codec = require(script.Parent.Codec)

type Options = {
	runId: string,
	testPathPattern: string?,
	testNamePattern: string?,
	subjects: { ModuleScript }?,
	drafts: boolean?,
}

type Failure = {
	id: string,
	name: string,
	reason: string,
}

type Source = {
	instance: string,
	digest: string,
	draft: boolean?,
}

type Result = {
	id: string,
	status: string,
	text: string,
	passed: number,
	failed: number,
	skipped: number,
	reason: string?,
	failures: { Failure },
	metrics: {},
	sources: { Source },
}

-- The text each module runs from, read once per run, and the read order.
type Texts = {
	drafts: boolean,
	read: { [Instance]: Text },
	order: { ModuleScript },
}

type Text = {
	source: string,
	draft: boolean,
}

const m = {}

-- privates

-- An editor text that differs from Source only in line endings is no draft.
local function textOf(texts: Texts, module: ModuleScript): Text
	const known = texts.read[module]
	if known then
		return known
	end

	const stored = module.Source
	local text = { source = stored, draft = false }
	if texts.drafts then
		const edited = ScriptEditorService:GetEditorSource(module)
		if edited ~= stored and Codec.digest(edited) ~= Codec.digest(stored) then
			text = { source = edited, draft = true }
		end
	end

	texts.read[module] = text
	table.insert(texts.order, module)
	return text
end

local function addSource(
	result: Result,
	seen: { [Instance]: boolean },
	texts: Texts,
	module: Instance
)
	if seen[module] or not module:IsA("ModuleScript") then
		return
	end

	assert(#result.sources < SOURCE_LIMIT, "record at most 128 spec and subject sources")
	seen[module] = true
	const text = textOf(texts, module)
	table.insert(result.sources, {
		instance = Codec.instancePath(module),
		digest = Codec.digest(text.source),
		draft = if text.draft then true else nil,
	})
end

local function recordSources(
	result: Result,
	seen: { [Instance]: boolean },
	texts: Texts,
	roots: { Instance },
	subjects: { ModuleScript }?
)
	for _, root in roots do
		for _, descendant in root:GetDescendants() do
			const subjectName = string.match(descendant.Name, "^(.+)%.spec$")
			if subjectName and descendant:IsA("ModuleScript") then
				addSource(result, seen, texts, descendant)
				const subject = descendant.Parent and descendant.Parent:FindFirstChild(subjectName)
				if subject then
					addSource(result, seen, texts, subject)
				end
			end
		end
	end
	for _, subject in subjects or {} do
		addSource(result, seen, texts, subject)
	end
end

-- Record the modules the specs required: every draft, then stored modules
-- outside `_Index` while there is room.
local function recordRequired(result: Result, seen: { [Instance]: boolean }, texts: Texts)
	for _, draft in { true, false } do
		for _, module in texts.order do
			const stored = #result.sources < SOURCE_LIMIT and not module:FindFirstAncestor("_Index")
			if texts.read[module].draft == draft and (draft or stored) then
				addSource(result, seen, texts, module)
			end
		end
	end
end

-- Jest looks a module up in its runner's cache before it reads Source, so a
-- missing entry built from editor text makes Jest run the draft. Returns the
-- function that puts the runner's constructor back.
local function loadDrafts(texts: Texts): () -> ()
	const build = JestRunner.new
	-- The language server's Roblox definitions leave loadstring out.
	const compile = getfenv().loadstring

	local function load(cache: { [ModuleScript]: { any } }, module: ModuleScript): { any }?
		const text = textOf(texts, module)
		if not text.draft then
			return nil
		end

		const body, message = compile(text.source, module:GetFullName())
		if not body then
			error("draft does not compile: " .. message, 2)
		end

		const environment = setmetatable({ script = module }, { __index = getfenv(body) })
		const entry = { body, environment }
		rawset(cache, module, entry)
		return entry
	end

	function JestRunner.new(...)
		const runner = build(...)
		setmetatable(runner._loadedModuleFns, { __index = load })
		return runner
	end

	return function()
		JestRunner.new = build
	end
end

local function checkRequest(roots: { Instance }, options: Options)
	assert(RunService:IsStudio() and RunService:IsEdit(), "run Jest in stopped Studio Edit")
	assert(#roots > 0, "provide at least one Jest project root")
	assert(type(options.runId) == "string", "runId is required")
end

-- The first line of `message`, without the positions Jest adds on each
-- rethrow. The label keeps `Codec.reason` from cutting the project's own.
local function failureLine(message: string): string
	local line = string.match(string.gsub(message, "\027%[[%d;]*m", ""), "^%s*(.*)")
	local rethrown
	repeat
		line, rethrown = string.gsub(line, "^%S*_Index%S*:%d+: ", "")
	until rethrown == 0
	return Codec.reason((string.gsub(line, "^%S+:%d+: ", "error: %0")))
end

local function addFailure(result: Result, name: string, reason: string)
	result.failed += 1
	if #result.failures < FAILURE_LIMIT then
		table.insert(result.failures, {
			id = "test-" .. tostring(result.failed),
			name = Codec.reason(name),
			reason = reason,
		})
	end
end

-- A suite that could not run has no tests, so it counts as one failure under
-- its own path.
local function recordFailures(result: Result, suites: { any })
	for _, suite in suites do
		for _, test in suite.testResults do
			if test.status == "failed" then
				const detail = test.failureMessages and test.failureMessages[1]
				const line = if detail then failureLine(detail) else "assertion failed"
				addFailure(result, test.fullName, line)
			end
		end
		const execution = suite.testExecError
		if execution then
			local line = failureLine(execution.message or "")
			if line == "" then
				line = failureLine(execution.stack or "")
			end

			const blank = line == "" or line == execution.name
			addFailure(result, suite.testFilePath, if blank then NO_MESSAGE else line)
		end
	end
	const first = result.failures[1]
	result.reason = if first
		then Codec.reason(first.name .. ": " .. first.reason)
		else "Jest run failed"
end

-- publics

-- Start a run in a spawned thread and return its run ID.
-- Collect it with `harness studio output --wait`.
function m.Start(roots: { Instance }, options: Options): string
	checkRequest(roots, options)
	task.spawn(m.RunAsync, roots, options)
	return options.runId
end

-- Run matching specs, record the digests of the text that ran and print the
-- buffer result. With `drafts`, specs and the modules they require run from
-- their current editor text.
function m.RunAsync(roots: { Instance }, options: Options): Result
	checkRequest(roots, options)

	const side = if RunService:IsServer() then "SERVER" else "CLIENT"
	const drafts = options.drafts == true
	const texts: Texts = { drafts = drafts, read = {}, order = {} }
	const result: Result = {
		id = options.runId,
		status = "fail",
		text = if drafts then "editor" else "stored",
		passed = 0,
		failed = 0,
		skipped = 0,
		failures = {},
		metrics = {},
		sources = {},
	}
	local restore = nil
	const ok, failure = pcall(function()
		const seen: { [Instance]: boolean } = {}
		recordSources(result, seen, texts, roots, options.subjects)
		if drafts then
			restore = loadDrafts(texts)
		end

		const status, response = jest.runCLI(roots[1], {
			ci = true,
			runInBand = true,
			passWithNoTests = true,
			reporters = {},
			silent = true,
			testPathPattern = options.testPathPattern,
			testNamePattern = options.testNamePattern,
		}, roots):awaitStatus()
		if drafts then
			recordRequired(result, seen, texts)
		end

		if status ~= "Resolved" then
			result.reason = Codec.reason("Jest " .. status .. ": " .. tostring(response))
			return
		end

		const summary = response.results
		result.passed = summary.numPassedTests
		result.skipped = summary.numPendingTests + summary.numTodoTests
		recordFailures(result, summary.testResults)
		if summary.wasInterrupted then
			result.status = "cancelled"
			result.reason = "Jest run interrupted"
		elseif not summary.success or summary.numFailedTestSuites > 0 or result.failed > 0 then
			result.status = "fail"
		elseif result.passed == 0 then
			result.status = "unrun"
			result.reason = "No Jest tests ran"
		else
			result.status = "pass"
			result.reason = nil
		end
	end)
	if restore then
		restore()
	end

	if not ok then
		result.reason = Codec.reason(failure)
	end

	for _, record in Codec.records(side, script.Name, options.runId, Codec.encode(result)) do
		print(record)
	end
	return result
end

return m
