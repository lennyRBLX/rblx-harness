const ReplicatedStorage = game:GetService("ReplicatedStorage")
const RunService = game:GetService("RunService")

const jest = require(ReplicatedStorage.Packages.jest)
const Codec = require(script.Parent.Codec)

type Options = {
	runId: string,
	testPathPattern: string?,
	testNamePattern: string?,
}

type Result = {
	id: string,
	status: string,
	passed: number,
	failed: number,
	skipped: number,
	reason: string?,
	metrics: {},
}

const m = {}

-- publics

function m.RunAsync(roots: { Instance }, options: Options): Result
	assert(RunService:IsStudio() and RunService:IsEdit(), "run Jest in stopped Studio Edit")
	assert(#roots > 0, "provide at least one Jest project root")

	const side = if RunService:IsServer() then "SERVER" else "CLIENT"
	const result: Result = {
		id = options.runId,
		status = "fail",
		passed = 0,
		failed = 0,
		skipped = 0,
		metrics = {},
	}
	const ok, failure = pcall(function()
		const status, response = jest.runCLI(roots[1], {
			ci = true,
			runInBand = true,
			passWithNoTests = true,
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
			result.reason = "Jest failed. See reporter output for details."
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
