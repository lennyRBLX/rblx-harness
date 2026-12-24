-- Records named signals, property changes and attribute changes of live
-- instances with their server times in one bounded buffer.
const BUFFER_LIMIT = 512
const PAGE_LIMIT = 200
const VALUE_DEPTH = 2
const PAGE = 100

const Workspace = game:GetService("Workspace")

const Calls = require(script.Parent.Calls)

export type Names = { Signals: { string }, Properties: { string }, Attributes: { string } }

export type Event = {
	Values: { [string]: unknown },
	Index: number,
	Time: number,
	Path: string,
	Kind: string,
	Name: string,
}

export type Page = {
	Events: { Event },
	Next: number,
	More: number,
	Dropped: number,
	Listeners: number,
}

const m = {
	__connections = {} :: { RBXScriptConnection },
	__events = {} :: { Event },
	__recorded = 0,
}

-- privates
local function record(path: string, kind: string, name: string, ...: unknown)
	const ok, now = pcall(Workspace.GetServerTimeNow, Workspace)
	assert(ok, "server clock unavailable")
	const values = {}
	for index = 1, select("#", ...) do
		values[tostring(index)] = Calls.Describe((select(index, ...)), VALUE_DEPTH)
	end

	m.__recorded += 1
	m.__events[(m.__recorded - 1) % BUFFER_LIMIT + 1] = {
		Index = m.__recorded,
		Time = now,
		Path = path,
		Kind = kind,
		Name = name,
		Values = values,
	}
end

-- publics
-- Listen to the named members of `target`; returns how many listeners it added
-- and how many now run. A name the target lacks adds none of them.
function m.Start(target: Instance, names: Names): { Added: number, Listeners: number }
	const path = target:GetFullName()
	const listeners = {}
	for _, name in names.Signals do
		const signal = (target :: any)[name]
		if typeof(signal) ~= "RBXScriptSignal" then
			error(`{name} is not a signal of {path}`, 2)
		end

		table.insert(listeners, {
			Signal = signal,
			Listen = function(...)
				record(path, "Signal", name, ...)
			end,
		})
	end

	for _, name in names.Properties do
		table.insert(listeners, {
			Signal = target:GetPropertyChangedSignal(name),
			Listen = function()
				record(path, "Property", name, (target :: any)[name])
			end,
		})
	end

	for _, name in names.Attributes do
		table.insert(listeners, {
			Signal = target:GetAttributeChangedSignal(name),
			Listen = function()
				record(path, "Attribute", name, target:GetAttribute(name))
			end,
		})
	end

	for _, listener in listeners do
		const connection = listener.Signal:Connect(function(...)
			-- Deferred signals never reach the bridge's own Destroying handler.
			if script:IsDescendantOf(game) then
				listener.Listen(...)
			else
				m.Stop()
			end
		end)
		table.insert(m.__connections, connection)
	end

	return { Added = #listeners, Listeners = #m.__connections }
end

-- The buffered events after index `since`, oldest first. `Next` is the index
-- to pass as `since` next, `More` counts the events left and `Dropped` those
-- the buffer lost.
function m.Read(since: number?, limit: number?): Page
	const start = since or 0
	const first = math.max(start, m.__recorded - BUFFER_LIMIT) + 1
	const last = math.min(m.__recorded, first - 1 + math.min(limit or PAGE, PAGE_LIMIT))
	const events = {}
	for index = first, last do
		table.insert(events, m.__events[(index - 1) % BUFFER_LIMIT + 1])
	end

	return {
		Events = events,
		Next = math.max(last, start),
		More = m.__recorded - last,
		Dropped = first - 1 - start,
		Listeners = #m.__connections,
	}
end

-- Disconnect every listener. The buffer keeps its events.
function m.Stop(): ()
	for _, connection in m.__connections do
		connection:Disconnect()
	end

	table.clear(m.__connections)
end

return m
