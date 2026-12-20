const SOURCE_LIMIT = 128

const ReplicatedStorage = game:GetService("ReplicatedStorage")
const RunService = game:GetService("RunService")

const jest = require(ReplicatedStorage.Packages.jest)
const Codec = require(script.Parent.Codec)

type Options = {
	runId: string,
	testPathPattern: string?,
	testNamePattern: string?,
	subjects: { ModuleScript }?,
}

type Source = {
	instance: string,
	digest: string,
}

type Result = {
	id: string,
	status: string,
	passed: number,
	failed: number,
	skipped: number,
	reason: string?,
	metrics: {},
	sources: { Source },
}

const m = {}

-- privates

local function addSource(sources: { Source }, seen: { [Instance]: boolean }, module: Instance)
	if seen[module] or not module:IsA("ModuleScript") then
		return
	end

	assert(#sources < SOURCE_LIMIT, "record at most 128 spec and subject sources")
	seen[module] = true
	table.insert(sources, {
		instance = Codec.instancePath(module),
		digest = Codec.digest(module.Source),
	})
end

local function recordSources(roots: { Instance }, subjects: { ModuleScript }?): { Source }
	const sources: { Source } = {}
	const seen: { [Instance]: boolean } = {}
	for _, root in roots do
		for _, descendant in root:GetDescendants() do
			const subjectName = string.match(descendant.Name, "^(.+)%.spec$")
			if subjectName and descendant:IsA("ModuleScript") then
				addSource(sources, seen, descendant)
				const subject = descendant.Parent and descendant.Parent:FindFirstChild(subjectName)
				if subject then
					addSource(sources, seen, subject)
				end
			end
		end
	end
	for _, subject in subjects or {} do
		addSource(sources, seen, subject)
	end
	return sources
end

local function checkRequest(roots: { Instance }, options: Options)
	assert(RunService:IsStudio() and RunService:IsEdit(), "run Jest in stopped Studio Edit")
	assert(#roots > 0, "provide at least one Jest project root")
	assert(type(options.runId) == "string", "runId is required")
end

local function failureLine(message: string): string
	const plain = string.gsub(message, "\027%[[%d;]*m", "")
	return Codec.reason(string.match(plain, "^%s*(.*)") or plain)
end

local function failureReason(summary): string
	local suiteFailure
	for _, suite in summary.testResults do
		for _, test in suite.testResults do
			if test.status == "failed" then
				const detail = test.failureMessages and test.failureMessages[1]
				const line = if detail then failureLine(detail) else "assertion failed"
				return Codec.reason(test.fullName .. ": " .. line)
			end
		end
		if not suiteFailure and suite.testExecError then
			suiteFailure = failureLine(suite.testExecError.message)
		end
	end
	return suiteFailure or "Jest run failed"
end

-- publics

-- Start a run in a spawned thread and return its run ID.
-- Collect it with `harness studio output --wait`.
function m.Start(roots: { Instance }, options: Options): string
	checkRequest(roots, options)
	task.spawn(m.RunAsync, roots, options)
	return options.runId
end

-- Run matching specs, record their source digests and print the buffer result.
function m.RunAsync(roots: { Instance }, options: Options): Result
	checkRequest(roots, options)

	const side = if RunService:IsServer() then "SERVER" else "CLIENT"
	const result: Result = {
		id = options.runId,
		status = "fail",
		passed = 0,
		failed = 0,
		skipped = 0,
		metrics = {},
		sources = {},
	}
	const ok, failure = pcall(function()
		result.sources = recordSources(roots, options.subjects)
		const status, response = jest.runCLI(roots[1], {
			ci = true,
			runInBand = true,
			passWithNoTests = true,
			reporters = {},
			silent = true,
			testPathPattern = options.testPathPattern,
			testNamePattern = options.testNamePattern,
		}, roots):awaitStatus()
		if status ~= "Resolved" then
			result.reason = Codec.reason("Jest " .. status .. ": " .. tostring(response))
			return
		end

		const summary = response.results
		result.passed = summary.numPassedTests
		result.failed = summary.numFailedTests
		result.skipped = summary.numPendingTests + summary.numTodoTests
		if summary.wasInterrupted then
			result.status = "cancelled"
			result.reason = "Jest run interrupted"
		elseif not summary.success or summary.numFailedTestSuites > 0 or result.failed > 0 then
			result.reason = failureReason(summary)
		elseif result.passed == 0 then
			result.status = "unrun"
			result.reason = "No Jest tests ran"
		else
			result.status = "pass"
		end
	end)
	if not ok then
		result.reason = Codec.reason(failure)
	end

	for _, record in Codec.records(side, script.Name, options.runId, Codec.encode(result)) do
		print(record)
	end
	return result
end

return m
