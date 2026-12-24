-- Engine doubles shared by the hot reload fixtures: instances with signals, attributes and
-- GUI rectangles, and the services the bridge uses. Not engine scheduling or access evidence.
return function(json)
	local d = {}

	local PARENTS = {
		Script = { "LuaSourceContainer", "BaseScript" },
		LocalScript = { "LuaSourceContainer", "BaseScript" },
		ModuleScript = { "LuaSourceContainer" },
		Frame = { "GuiObject" },
		ScrollingFrame = { "GuiObject" },
		TextLabel = { "GuiObject" },
		TextBox = { "GuiObject" },
		TextButton = { "GuiObject", "GuiButton" },
		ImageButton = { "GuiObject", "GuiButton" },
		ScreenGui = { "LayerCollector" },
		BillboardGui = { "LayerCollector" },
	}

	function d.signal()
		local handlers = {}
		local signal = { signal = true, handlers = handlers }
		function signal:Connect(callback)
			local connection = {}
			function connection:Disconnect()
				handlers[connection] = nil
			end
			handlers[connection] = callback
			return connection
		end
		function signal:Fire(...)
			for _, callback in table.clone(handlers) do
				callback(...)
			end
		end
		function signal:Count()
			local count = 0
			for _ in handlers do
				count += 1
			end
			return count
		end
		return signal
	end

	local methods = {}
	function d.new(class, name, parent, properties)
		local object = {
			class = class,
			ClassName = class,
			Name = name or class,
			attributes = {},
			children = {},
			changed = {},
			Destroying = d.signal(),
		}
		for key, value in properties or {} do
			object[key] = value
		end
		setmetatable(object, {
			__index = function(self, key)
				if key == "Parent" then
					return rawget(self, "parent")
				end
				return methods[key] or self:FindFirstChild(key)
			end,
			__newindex = function(self, key, value)
				if key ~= "Parent" then
					rawset(self, key, value)
					return
				end
				local old = rawget(self, "parent")
				if old then
					table.remove(old.children, table.find(old.children, self))
				end
				rawset(self, "parent", value)
				if value then
					table.insert(value.children, self)
				end
			end,
		})
		object.Parent = parent
		return object
	end
	function methods:IsA(class)
		return self.class == class or table.find(PARENTS[self.class] or {}, class) ~= nil
	end
	function methods:GetChildren()
		return table.clone(self.children)
	end
	function methods:GetDescendants()
		local out = {}
		for _, child in self.children do
			table.insert(out, child)
			table.move(child:GetDescendants(), 1, #child:GetDescendants(), #out + 1, out)
		end
		return out
	end
	function methods:FindFirstChild(name)
		for _, child in rawget(self, "children") do
			if child.Name == name then
				return child
			end
		end
		return nil
	end
	methods.WaitForChild = methods.FindFirstChild
	function methods:IsDescendantOf(ancestor)
		local parent = self.Parent
		while parent do
			if parent == ancestor then
				return true
			end
			parent = parent.Parent
		end
		return false
	end
	function methods:GetFullName()
		local parent = self.Parent
		return if parent and parent.Parent then `{parent:GetFullName()}.{self.Name}` else self.Name
	end
	function methods:GetAttribute(name)
		return self.attributes[name]
	end
	function methods:GetAttributes()
		return table.clone(self.attributes)
	end
	local function changed(self, key)
		self.changed[key] = self.changed[key] or d.signal()
		return self.changed[key]
	end
	function methods:SetAttribute(name, value)
		self.attributes[name] = value
		changed(self, `@{name}`):Fire()
	end
	function methods:GetAttributeChangedSignal(name)
		return changed(self, `@{name}`)
	end
	function methods:GetPropertyChangedSignal(name)
		assert(rawget(self, name) ~= nil, `{name} is not a valid property name.`)
		return changed(self, name)
	end
	-- Sets a property and fires its signal, as the engine would.
	function d.set(object, name, value)
		rawset(object, name, value)
		changed(object, name):Fire()
	end
	function methods:Destroy()
		self.Destroying:Fire()
		self.Parent = nil
	end
	function methods:Invoke(request)
		return self.OnInvoke(request)
	end

	function d.typeof(value)
		if type(value) == "table" then
			if rawget(value, "class") then
				return "Instance"
			elseif rawget(value, "signal") then
				return "RBXScriptSignal"
			end
		end
		return typeof(value)
	end

	-- A data model on `side`: Edit, Server or Client. `log` is the output history.
	function d.place(side)
		local game = d.new("DataModel")
		local log, clock, ids = {}, 100, 0
		local services = {
			RunService = {
				IsStudio = function()
					return true
				end,
				IsRunning = function()
					return side ~= "Edit"
				end,
				IsServer = function()
					return side ~= "Client"
				end,
				IsClient = function()
					return side == "Client"
				end,
			},
			ScriptEditorService = {
				GetEditorSource = function(_, module)
					return rawget(module, "Draft") or module.Source
				end,
			},
			LogService = {
				GetLogHistory = function()
					return log
				end,
			},
			HttpService = {
				JSONEncode = function(_, value)
					return json.serialize(value)
				end,
				GenerateGUID = function()
					ids += 1
					return `0-{ids}`
				end,
			},
			GuiService = {
				GetInsetArea = function()
					return { Min = { X = 0, Y = -58 }, Max = { X = 800, Y = 542 } }
				end,
			},
		}
		services.Workspace = d.new("Workspace", nil, game)
		rawset(services.Workspace, "GetServerTimeNow", function()
			clock += 1
			return clock
		end)
		d.new("ServerScriptService", nil, game)
		d.new("ReplicatedStorage", nil, game)
		local player = d.new("Player", "Player1", d.new("Players", nil, game))
		game.Players.LocalPlayer = player
		d.new("PlayerScripts", nil, player)
		d.new("PlayerGui", nil, player)
		rawset(game, "GetService", function(self, name)
			return services[name] or assert(self:FindFirstChild(name), name)
		end)
		return game, log
	end

	-- The globals of a script in `game`. Spawned threads run at once; `threads` holds them.
	function d.engine(game, threads)
		local task = {
			spawn = function(callback)
				local thread = coroutine.create(callback)
				assert(coroutine.resume(thread))
				table.insert(threads, thread)
				return thread
			end,
			delay = function() end,
			wait = function() end,
		}
		task.defer = task.spawn
		return {
			game = game,
			typeof = d.typeof,
			task = task,
			Instance = { new = d.new },
			Enum = { ScreenInsets = { None = "None" } },
		}
	end

	-- `require` for `engine`: `live` holds modules the game already loaded, a bridge module or
	-- any other one loads from its text once. A syntax error only reaches `log`, as in Studio.
	function d.loader(Harness, engine, log, live)
		local loaded = live or {}
		local function load(module)
			if loaded[module] == nil then
				if Harness.bodies[module.Name] and module.Parent and module.Parent.Command then
					loaded[module] = Harness.Load(module, engine, load)
					return loaded[module]
				end
				local compiled, cause = pcall(Harness.Compile, module.Source, module.Name)
				if not compiled then
					table.insert(log, { message = cause })
					error("Requested module experienced an error while loading", 0)
				end
				loaded[module] = Harness.Run(module, engine, load)
			end
			return loaded[module]
		end
		return load
	end

	return d
end
