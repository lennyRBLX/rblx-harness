-- Calls a module's function by name and turns the outcome into plain values
-- that cross a BindableFunction and encode as JSON.
const DESCRIBE_DEPTH = 4
const ENTRY_LIMIT = 64

const LogService = game:GetService("LogService")

export type Request = {
	Args: { [string]: unknown },
	ArgCount: number,
	Method: boolean,
	Member: string,
}

export type Call = {
	Values: { [string]: unknown },
	RequestId: string?,
	Message: string?,
	Status: string,
	Count: number,
}

const m = {}

-- publics
-- A plain copy of a value: Instances become their full names, other engine
-- values and binary strings their description, and tables stop at a depth and
-- size.
function m.Describe(value: unknown, depth: number?): unknown
	const kind = typeof(value)
	if kind == "nil" or kind == "boolean" then
		return value
	elseif kind == "string" then
		return if utf8.len(value) then value else `string of {#value} bytes`
	elseif kind == "number" then
		return if value == value and math.abs(value) ~= math.huge then value else tostring(value)
	elseif kind == "Instance" then
		return { Instance = value:GetFullName(), ClassName = value.ClassName }
	elseif kind ~= "table" then
		return `{kind} {tostring(value)}`
	end

	const remaining = depth or DESCRIBE_DEPTH
	if remaining <= 0 then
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

		out[tostring(m.Describe(tostring(key)))] = m.Describe(item, remaining - 1)
	end

	return out
end

-- The line number and cause of the newest output line from the script `name`,
-- as `12: cause`. Studio names a syntax error only in the output.
function m.LoadErrorAsync(name: string): string?
	task.wait()
	const pattern = string.gsub(name, "%p", "%%%0") .. ":(%d+: .+)$"
	const history = LogService:GetLogHistory()
	for index = #history, 1, -1 do
		const cause = string.match(history[index].message, pattern)
		if cause then
			return cause
		end
	end

	return nil
end

-- Call the requested function of the module value `load` returns after `true`,
-- or fail with the cause it returns after `false`, and record the outcome in
-- `call`.
function m.Run(call: Call, request: Request, load: () -> (boolean, any)): ()
	const args = table.create(request.ArgCount)
	for index = 1, request.ArgCount do
		args[index] = request.Args[tostring(index)]
	end

	const results = table.pack(pcall(function()
		const loaded, live = load()
		if not loaded then
			error(live, 2)
		end

		const member = if type(live) == "table" then live[request.Member] else nil
		if type(member) ~= "function" then
			error(`{request.Member} is not a function of the module`, 2)
		elseif request.Method then
			return member(live, table.unpack(args, 1, request.ArgCount))
		end

		return member(table.unpack(args, 1, request.ArgCount))
	end))
	if not results[1] then
		call.Status = "Failed"
		call.Message = tostring(results[2])
		return
	end

	call.Count = results.n - 1
	for index = 2, results.n do
		call.Values[tostring(index - 1)] = m.Describe(results[index])
	end

	call.Status = "Returned"
end

return m
