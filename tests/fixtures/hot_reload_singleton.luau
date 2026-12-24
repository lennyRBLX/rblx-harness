-- HRS: offline doubles for singleton patches; not engine scheduling or access evidence.
return function(Harness, input)
	local Core, commands = Harness.Core, Harness.commands
	local oldSource, patchedSource, secondSource = input.old, input.patched, input.second
	local objects, deferred, timers = {}, {}, {}
	local methods = {}
	-- No fixture here watches anything, so the bridge's teardown handler never runs.
	local destroying = { Connect = function() end }
	local function instance(class, name, parent)
		local object = { class = class, Name = name or class, Parent = parent, attrs = {}, Destroying = destroying, Archivable = true }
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
			or (class == "BaseScript" and (self.class == "Script" or self.class == "LocalScript"))
			or (class == "LuaSourceContainer" and (self.class == "ModuleScript" or self.class == "Script"))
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
	function methods:GetDescendants()
		local result = {}
		for _, child in self:GetChildren() do
			table.insert(result, child)
			for _, descendant in child:GetDescendants() do
				table.insert(result, descendant)
			end
		end
		return result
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
	function methods:Destroy()
		self.Parent = nil
	end
	function methods:Clone()
		local clone = instance(self.class, self.Name)
		clone.Source = self.Source
		for _, child in self:GetChildren() do
			child:Clone().Parent = clone
		end
		return clone
	end
	function methods:Invoke(request)
		return self.OnInvoke(request)
	end

	local game = instance("DataModel")
	local container = instance("ServerScriptService", nil, game)
	local storage = instance("ReplicatedStorage", nil, game)
	instance("Players", nil, game)
	local target = instance("ModuleScript", "Shop", storage)
	target.Source = oldSource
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
	local editor = {}
	function editor:GetEditorSource(object)
		return object.Source
	end
	function game:GetService(name)
		return name == "RunService" and runService
			or name == "ScriptEditorService" and editor
			or self:FindFirstChild(name)
	end
	local Instance = { new = instance }

	assert(commands.bootstrap(game, Instance).Status == "Booting")
	local root = container:FindFirstChild("__HarnessHotReload_HRS")

	-- The live singleton holds state in fields and behavior in functions.
	local live = { Count = 0 }
	function live:Price()
		return 10
	end
	function live:Buy()
		self.Count += 1
		return self:Price()
	end
	local cachedBuy = live.Buy
	local function candidate(price)
		local fresh = { Count = 0 }
		function fresh:Price()
			return price
		end
		function fresh:Buy()
			self.Count += 1
			return self:Price()
		end
		return fresh
	end
	local engine, bridgeModules = { game = game, Instance = Instance }, {}
	local function requireModule(module)
		if module.Parent == root then
			bridgeModules[module] = bridgeModules[module] or Harness.Load(module, engine, requireModule)
			return bridgeModules[module]
		end
		if module == target then
			return live
		end
		if module.Source == patchedSource then
			return candidate(25)
		end
		assert(module.Source == secondSource, "unexpected candidate source")
		return candidate(30)
	end
	local task = {}
	function task.defer(callback)
		local handle = { callback = callback }
		table.insert(deferred, handle)
		return handle
	end
	function task.delay(_, callback)
		table.insert(timers, callback)
	end
	function task.cancel(handle)
		handle.cancelled = true
	end
	local function flush()
		while #deferred > 0 do
			local handle = table.remove(deferred, 1)
			if not handle.cancelled then
				handle.callback()
			end
		end
		for _, timer in timers do
			timer()
		end
		table.clear(timers)
	end
	local function candidates()
		local count = 0
		for _, child in storage:GetChildren() do
			if string.find(child.Name, "^__HotCandidate_") and rawget(child, "Parent") then
				count += 1
			end
		end
		return count
	end
	engine.task = task
	function engine.typeof(value)
		return type(value) == "table" and rawget(value, "class") and "Instance" or typeof(value)
	end
	Harness.Load(root.Runner, engine, requireModule)
	assert(commands.bridge(game).Status == "Ready")

	-- Singleton patch: functions rebind, state fields stay.
	live.Count = 3
	local accepted = commands.patch(game)
	assert(accepted.Accepted)
	flush()
	local status = commands.status(game)
	assert(status.Status == "Applied", status.Message)
	assert(status.Revision == 1 and status.CanUndo and status.Mode == "Singleton")
	assert(status.Source == patchedSource and target.Source == oldSource)
	assert(live.Count == 3 and live:Price() == 25 and live:Buy() == 25 and live.Count == 4)
	assert(cachedBuy(live) == 25, "a cached method still calls the rebound Price through self")
	print("HRS patch pass")

	-- A stale revision refuses before creating a candidate.
	local before = candidates()
	assert(not pcall(commands.patch, game), "stale revision must refuse")
	assert(candidates() == before)

	-- Undo restores the previous functions and keeps state.
	commands.undo(game)
	flush()
	status = commands.status(game)
	assert(status.Status == "Applied", status.Message)
	assert(status.Revision == 2 and not status.CanUndo and status.Source == oldSource)
	assert(live:Price() == 10 and live.Count == 5)
	print("HRS undo pass")

	-- A pair that matches zero or several times refuses the whole patch in the connector.
	before = candidates()
	local okZero, zero = pcall(commands.zero, game)
	assert(not okZero and string.find(tostring(zero), "matches zero times"), tostring(zero))
	local okMany, many = pcall(commands.many, game)
	assert(not okMany and string.find(tostring(many), "matches several times"), tostring(many))
	assert(candidates() == before and commands.status(game).Revision == 2 and live:Price() == 10)
	-- The bridge refuses the same pairs on its own copy of the live source.
	assert(not pcall(Core.ApplyPairs, oldSource, { { Find = "return 99", Replace = "x" } }))
	assert(not pcall(Core.ApplyPairs, "aaa", { { Find = "aa", Replace = "b" } }), "overlapping matches refuse")
	print("HRS refused pair pass")

	-- The next patch applies against the source the bridge now holds.
	commands.second(game)
	flush()
	status = commands.status(game)
	assert(status.Status == "Applied" and status.Revision == 3, status.Message)
	assert(live:Price() == 30 and status.Source == secondSource)

	-- A function replaced outside the reloader blocks undo.
	live.Price = function()
		return 0
	end
	commands.undo3(game)
	flush()
	assert(commands.status(game).Status == "Failed" and live:Price() == 0)
	print("HRS pass")
end
