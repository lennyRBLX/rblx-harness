-- HRI: offline doubles for live singleton calls; not engine scheduling or access evidence.
return function(Harness)
	local commands = Harness.commands
	local objects, threads = {}, {}
	local methods = {}
	-- No fixture here watches anything, so the bridge's teardown handler never runs.
	local destroying = { Connect = function() end }
	local function instance(class, name, parent)
		local object = { class = class, ClassName = class, Name = name or class, Parent = parent, attrs = {}, Destroying = destroying }
		setmetatable(object, {
			__index = function(self, key)
				return methods[key] or self:FindFirstChild(key)
			end,
		})
		table.insert(objects, object)
		return object
	end
	function methods:IsA(class)
		return self.class == class
	end
	function methods:GetChildren()
		local children = {}
		for _, object in objects do
			if rawget(object, "Parent") == self then
				table.insert(children, object)
			end
		end
		return children
	end
	function methods:FindFirstChild(name)
		for _, child in self:GetChildren() do
			if child.Name == name then
				return child
			end
		end
		return nil
	end
	function methods:IsDescendantOf(ancestor)
		local parent = rawget(self, "Parent")
		while parent do
			if parent == ancestor then
				return true
			end
			parent = rawget(parent, "Parent")
		end
		return false
	end
	function methods:GetFullName()
		return self.Name
	end
	function methods:GetAttribute(name)
		return self.attrs[name]
	end
	function methods:SetAttribute(name, value)
		self.attrs[name] = value
	end
	function methods:GetAttributes()
		return table.clone(self.attrs)
	end
	function methods:Invoke(request)
		return self.OnInvoke(request)
	end

	local game = instance("DataModel")
	local container = instance("ServerScriptService", nil, game)
	local storage = instance("ReplicatedStorage", nil, game)
	local target = instance("ModuleScript", "Shop", storage)
	local runService = {}
	function runService:IsStudio()
		return true
	end
	function runService:IsRunning()
		return true
	end
	function runService:IsServer()
		return true
	end
	function runService:IsClient()
		return false
	end
	function game:GetService(name)
		return name == "RunService" and runService or self:FindFirstChild(name)
	end
	local Instance = { new = instance }

	assert(commands.bootstrap(game, Instance).Status == "Booting")
	local root = container:FindFirstChild("__HarnessHotReload_HRI")

	-- The live singleton; a connector require would return a separate copy.
	local live = { Count = 0 }
	function live:Buy(amount)
		self.Count += amount
		return self.Count
	end
	function live.Echo(first, second)
		return first == nil, second
	end
	function live.Shape()
		return nil, { Nested = { Value = 1 }, Odd = 0 / 0 }, target
	end
	function live:Slow()
		coroutine.yield()
		return "done"
	end
	function live:Broken()
		error("broken on purpose", 0)
	end
	local engine, bridgeModules = { game = game, Instance = Instance }, {}
	local function requireModule(module)
		if module.Parent == root then
			bridgeModules[module] = bridgeModules[module] or Harness.Load(module, engine, requireModule)
			return bridgeModules[module]
		end
		assert(module == target, "unexpected require")
		return live
	end
	local task = {}
	function task.spawn(callback)
		local thread = coroutine.create(callback)
		assert(coroutine.resume(thread))
		table.insert(threads, thread)
		return thread
	end
	function task.defer(callback)
		return task.spawn(callback)
	end
	function task.delay() end
	engine.task = task
	function engine.typeof(value)
		return type(value) == "table" and rawget(value, "class") and "Instance" or typeof(value)
	end
	Harness.Load(root.Runner, engine, requireModule)
	assert(commands.status(game).Status == "Ready")

	-- A method call runs on the live table and changes its state.
	live.Count = 3
	local bought = commands.buy(game)
	assert(bought.Status == "Returned", bought.Message)
	assert(bought.Count == 1 and bought.Values["1"] == 5 and live.Count == 5)
	print("HRI method pass")

	-- A function call keeps nil arguments in place.
	local echoed = commands.echo(game)
	assert(echoed.Status == "Returned" and echoed.Count == 2, echoed.Message)
	assert(echoed.Values["1"] == true and echoed.Values["2"] == "x")
	-- Results cross the BindableFunction as plain values.
	local shaped = commands.shape(game)
	assert(shaped.Status == "Returned" and shaped.Count == 3, shaped.Message)
	assert(shaped.Values["1"] == nil and shaped.Values["2"].Nested.Value == 1)
	assert(shaped.Values["2"].Odd == "nan" or shaped.Values["2"].Odd == "-nan")
	assert(shaped.Values["3"].Instance == "Shop" and shaped.Values["3"].ClassName == "ModuleScript")
	print("HRI values pass")

	-- A yielding call reports Running, and its request ID collects it after it returns.
	local slow = commands.slow(game)
	assert(slow.Status == "Running", slow.Status)
	local running = commands.status(game).RunningCalls
	assert(#running == 1 and running[1] == slow.RequestId)
	assert(coroutine.resume(threads[#threads]))
	local collected = commands.collect(game)
	assert(collected.Status == "Returned" and collected.Values["1"] == "done")
	print("HRI running pass")

	-- Errors and missing functions fail the call and leave the bridge usable.
	local broken = commands.broken(game)
	assert(broken.Status == "Failed" and string.find(broken.Message, "broken on purpose"))
	local missing = commands.missing(game)
	assert(missing.Status == "Failed" and string.find(missing.Message, "is not a function"))
	assert(not pcall(commands.unknown, game), "an unknown RequestId must refuse")
	assert(not pcall(commands.buy, game), "a reused RequestId must refuse")
	assert(commands.again(game).Values["1"] == 7)
	print("HRI pass")
end
