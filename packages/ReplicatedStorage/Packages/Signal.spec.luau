const NUMBER_PAYLOAD = 10

const JestGlobals = require(script.Parent.JestGlobals)
const Signal = require(script.Parent.Signal)

const afterEach = JestGlobals.afterEach
const beforeEach = JestGlobals.beforeEach
const describe = JestGlobals.describe
const expect = JestGlobals.expect
const test = JestGlobals.test

describe("Signal", function()
	local signal
	local event
	local signalWrap

	local function finishDeferredAsync()
		task.defer(coroutine.running())
		coroutine.yield()
	end

	beforeEach(function()
		signal = Signal.new()
		event = Instance.new("BindableEvent")
		signalWrap = Signal.Wrap(event.Event)
	end)

	afterEach(function()
		signal:Destroy()
		signalWrap:Destroy()
		event:Destroy()
	end)

	describe("Constructor", function()
		test("Creates a signal and delivers its arguments", function(_, done)
			expect.assertions(3)
			expect(Signal.Is(signal)).toBe(true)
			task.defer(signal.Fire, signal, 10, 20)
			const n1, n2 = signal:Wait()
			expect(n1).toBe(10)
			expect(n2).toBe(20)
			done()
		end)

		test("Wraps a BindableEvent and delivers its argument", function(_, done)
			expect.assertions(2)
			expect(Signal.Is(signalWrap)).toBe(true)
			task.defer(event.Fire, event, 42)
			expect(signalWrap:Wait()).toBe(42)
			done()
		end)
	end)

	describe("FireDeferred", function()
		test("Fire primitive argument", function(_, done)
			expect.assertions(1)
			const received = {}
			signal:Connect(function(value)
				table.insert(received, value)
			end)
			signal:FireDeferred(NUMBER_PAYLOAD)
			finishDeferredAsync()
			expect(received[1]).toBe(NUMBER_PAYLOAD)
			done()
		end)

		test("Fire a reference based argument", function(_, done)
			expect.assertions(1)
			const send = { 10, 20 }
			const received = {}
			signal:Connect(function(value)
				table.insert(received, value)
			end)
			signal:FireDeferred(send)
			finishDeferredAsync()
			expect(received[1]).toBe(send)
			done()
		end)
	end)

	describe("Fire", function()
		test("Fire primitive argument", function()
			const received = {}
			signal:Connect(function(value)
				table.insert(received, value)
			end)
			signal:Fire(NUMBER_PAYLOAD)
			expect(received[1]).toBe(NUMBER_PAYLOAD)
		end)

		test("Fire a reference based argument", function()
			const send = { 10, 20 }
			const received = {}
			signal:Connect(function(value)
				table.insert(received, value)
			end)
			signal:Fire(send)
			expect(received[1]).toBe(send)
		end)
	end)

	describe("ConnectOnce", function()
		test("Only capture first fire", function()
			const received = {}
			const connection = signal:ConnectOnce(function(value)
				table.insert(received, value)
			end)
			expect(connection.Connected).toBe(true)
			signal:Fire(10)
			expect(connection.Connected).toBe(false)
			signal:Fire(20)
			expect(received[1]).toBe(10)
		end)
	end)

	describe("Wait", function()
		test("Returns all arguments when the signal fires", function(_, done)
			expect.assertions(3)
			task.defer(signal.Fire, signal, 10, 20, 30)
			const n1, n2, n3 = signal:Wait()
			expect(n1).toBe(10)
			expect(n2).toBe(20)
			expect(n3).toBe(30)
			done()
		end)
	end)

	describe("DisconnectAll", function()
		test("Disconnect all connections", function()
			signal:Connect(function() end)
			signal:Connect(function() end)
			expect(#signal:GetConnections()).toBe(2)
			signal:DisconnectAll()
			expect(#signal:GetConnections()).toBe(0)
		end)
	end)

	describe("Disconnect", function()
		test("Disconnect connection", function()
			const con = signal:Connect(function() end)
			expect(#signal:GetConnections()).toBe(1)
			con:Disconnect()
			expect(#signal:GetConnections()).toBe(0)
		end)

		test("Still work if connections disconnected while firing", function()
			local a = 0
			local c
			signal:Connect(function()
				a += 1
			end)
			c = signal:Connect(function()
				c:Disconnect()
				a += 1
			end)
			signal:Connect(function()
				a += 1
			end)
			signal:Fire()
			expect(a).toBe(3)
		end)

		test("Delivers deferred events when a listener disconnects itself", function(_, done)
			expect.assertions(1)
			local a = 0
			local c
			signal:Connect(function()
				a += 1
			end)
			c = signal:Connect(function()
				c:Disconnect()
				a += 1
			end)
			signal:Connect(function()
				a += 1
			end)
			signal:FireDeferred()
			finishDeferredAsync()
			expect(a).toBe(3)
			done()
		end)
	end)
end)
