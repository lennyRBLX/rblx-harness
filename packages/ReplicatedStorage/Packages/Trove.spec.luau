const CONSTRUCTOR_MESSAGE = "abc"

const Workspace = game:GetService("Workspace")

const JestGlobals = require(script.Parent.JestGlobals)
const Trove = require(script.Parent.Trove)

const afterEach = JestGlobals.afterEach
const beforeEach = JestGlobals.beforeEach
const describe = JestGlobals.describe
const expect = JestGlobals.expect
const jest = JestGlobals.jest
const test = JestGlobals.test

describe("Trove", function()
	local trove
	local part

	beforeEach(function()
		trove = Trove.new()
		part = Instance.new("Part")
	end)

	afterEach(function()
		trove:Destroy()
		part:Destroy()
	end)

	test("Add and clean up roblox instance", function()
		part.Parent = Workspace
		trove:Add(part)
		trove:Destroy()
		expect(part.Parent).toBeNil()
	end)

	test("Add and clean up roblox connection", function()
		const connection = Workspace.Changed:Connect(function() end)
		trove:Add(connection)
		trove:Destroy()
		expect(connection.Connected).toBe(false)
	end)

	test("Add and clean up a table with a destroy method", function()
		const tbl = {Destroyed = false}
		function tbl:Destroy()
			self.Destroyed = true
		end
		trove:Add(tbl)
		trove:Destroy()
		expect(tbl.Destroyed).toBe(true)
	end)

	test("Add and clean up a table with a disconnect method", function()
		const tbl = {Connected = true}
		function tbl:Disconnect()
			self.Connected = false
		end
		trove:Add(tbl)
		trove:Destroy()
		expect(tbl.Connected).toBe(false)
	end)

	test("Add and clean up a function", function()
		const cleanup, callback = jest.fn()
		trove:Add(callback)
		trove:Destroy()
		expect(cleanup).toHaveBeenCalledTimes(1)
	end)

	test("Allow a custom cleanup method", function()
		const tbl = {Cleaned = false}
		function tbl:Cleanup()
			self.Cleaned = true
		end
		trove:Add(tbl, "Cleanup")
		trove:Destroy()
		expect(tbl.Cleaned).toBe(true)
	end)

	test("Return the object passed to add", function()
		const part2 = trove:Add(part)
		expect(part).toBe(part2)
		trove:Destroy()
	end)

	test("Fail to add object without proper cleanup method", function()
		const tbl = {}
		expect(function()
			trove:Add(tbl)
		end).toThrow()
	end)

	test("Construct an object and add it", function()
		const class = {}
		class.__index = class
		function class.new(msg)
			const self = setmetatable({}, class)
			self._msg = msg
			self._destroyed = false
			return self
		end

		function class:Destroy()
			self._destroyed = true
		end
		const obj = trove:Construct(class, CONSTRUCTOR_MESSAGE)
		expect(typeof(obj)).toBe("table")
		expect(getmetatable(obj)).toBe(class)
		expect(obj._msg).toBe(CONSTRUCTOR_MESSAGE)
		expect(obj._destroyed).toBe(false)
		trove:Destroy()
		expect(obj._destroyed).toBe(true)
	end)

	test("Connect to a signal", function()
		const connection = trove:Connect(Workspace.Changed, function() end)
		expect(typeof(connection)).toBe("RBXScriptConnection")
		expect(connection.Connected).toBe(true)
		trove:Destroy()
		expect(connection.Connected).toBe(false)
	end)

	test("Remove an object", function()
		const connection = trove:Connect(Workspace.Changed, function() end)
		expect(trove:Remove(connection)).toBe(true)
		expect(connection.Connected).toBe(false)
	end)

	test("Releases owned resources when the attached instance is destroyed", function(_, done)
		expect.assertions(2)
		part.Parent = Workspace
		const thread = coroutine.running()
		const owned = trove:Connect(Workspace.Changed, function() end)
		trove:Add(function()
			task.defer(thread)
		end)
		const connection = trove:AttachToInstance(part)
		expect(connection.Connected).toBe(true)
		part:Destroy()
		coroutine.yield()
		expect(owned.Connected).toBe(false)
		done()
	end)

	test("Fail to attach to instance not in hierarchy", function()
		expect(function()
			trove:AttachToInstance(part)
		end).toThrow()
	end)
end)
