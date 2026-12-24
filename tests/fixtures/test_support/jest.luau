-- Runs shared/test_support/JestDriver.luau and the bundled Jest packages under Lute over a small
-- DataModel, so a Jest update that changes its module loader fails here. Argument: harness root.
-- Lute has no getfenv or setfenv: a chunk's environment reads through a target they replace.
local fs = require("@std/fs")
local luau = require("@std/luau")
local task = require("@std/task")

local _, harness = ...
local host = table.clone(_G)
local members = {}
local cells = {}

local function loadChunk(source, name, target)
	local cell = { target = target }
	local body = luau.load(luau.compile(source), name, setmetatable({}, {
		__index = function(_, key)
			return cell.target[key]
		end,
		__newindex = function(_, key, value)
			cell.target[key] = value
		end,
	}))
	cells[body] = cell
	return body
end

local function newInstance(className, name, source)
	local data = { Name = name or className, ClassName = className, Source = source, Children = {} }
	local instance = newproxy(true)
	function data.GetChildren()
		return table.clone(data.Children)
	end
	function data.GetDescendants()
		local out = {}
		for _, child in data.Children do
			table.insert(out, child)
			table.move(child:GetDescendants(), 1, #child:GetDescendants(), #out + 1, out)
		end
		return out
	end
	function data.IsA(_, class)
		return class == className or class == "Instance"
	end
	data.isA = data.IsA
	function data.FindFirstChild(_, childName)
		for _, child in data.Children do
			if child.Name == childName then
				return child
			end
		end
		return nil
	end
	function data.FindFirstAncestor(_, ancestorName)
		local at = data.Parent
		while at and at.Name ~= ancestorName do
			at = at.Parent
		end
		return at
	end
	function data.GetFullName()
		local parts, at = {}, instance
		while at and at.ClassName ~= "DataModel" do
			table.insert(parts, 1, at.Name)
			at = at.Parent
		end
		return table.concat(parts, ".")
	end
	local meta = getmetatable(instance)
	function meta.__index(_, key)
		local value = data[key]
		if value == nil and key ~= "Parent" then
			value = data.FindFirstChild(nil, key)
			if value == nil then
				error(`{tostring(key)} is not a valid member of {className} "{data.GetFullName()}"`, 2)
			end
		end
		return value
	end
	function meta.__newindex(_, key, value)
		data[key] = value
		if key == "Parent" and value then
			table.insert(members[value].Children, instance)
		end
	end
	function meta.__tostring()
		return data.Name
	end
	members[instance] = data
	return instance
end

local function add(parent, class, name, source)
	local made = newInstance(class, name, source)
	made.Parent = parent
	return made
end

-- A vendored package keeps its modules in `src` or `lib`, with no Luau file beside it.
local function moduleFolder(folder)
	local inner = nil
	for _, entry in fs.listDirectory(folder) do
		if string.match(entry.name, "%.luau?$") then
			return folder
		elseif entry.type == "dir" and (entry.name == "src" or entry.name == "lib") then
			inner = folder .. "/" .. entry.name
		end
	end
	return inner or folder
end

local function loadFolder(parent, path, name)
	local folder = moduleFolder(path)
	local class, source = "Folder", nil
	for _, init in { "/init.luau", "/init.lua" } do
		if fs.exists(folder .. init) then
			class, source = "ModuleScript", fs.readFileToString(folder .. init)
		end
	end
	local node = add(parent, class, name, source)
	for _, entry in fs.listDirectory(folder) do
		local stem = string.match(entry.name, "^(.+)%.luau?$")
		if entry.type == "dir" then
			loadFolder(node, folder .. "/" .. entry.name, entry.name)
		elseif stem and stem ~= "init" then
			add(node, "ModuleScript", stem, fs.readFileToString(folder .. "/" .. entry.name))
		end
	end
	return node
end

local root = newInstance("DataModel", "Game")
local replicated = add(root, "ReplicatedStorage")
loadFolder(replicated, harness .. "/packages/ReplicatedStorage/Packages", "Packages")
loadFolder(replicated, harness .. "/shared/test_support", "TestSupport")

local drafts = {}
local services = {
	ReplicatedStorage = replicated,
	RunService = {
		IsStudio = function()
			return true
		end,
		IsEdit = function()
			return true
		end,
		IsServer = function()
			return false
		end,
	},
	ScriptEditorService = {
		GetEditorSource = function(_, module)
			return drafts[module] or module.Source
		end,
	},
	HttpService = {},
	ScriptService = {},
	UserInputService = {},
}
local flags = {}
for _, kind in { "Flag", "Int", "String" } do
	members[root]["DefineFast" .. kind] = function(_, name, value)
		flags[name] = value
	end
	members[root]["GetFast" .. kind] = function(_, name)
		return flags[name]
	end
end
members[root].GetService = function(_, name)
	return services[name] or error(`'{name}' is not a valid Service name`)
end

local base = setmetatable({
	_G = {},
	shared = {},
	game = root,
	workspace = newInstance("Workspace"),
	tick = os.clock,
	time = os.clock,
	warn = print,
	unpack = table.unpack,
	Instance = { new = newInstance },
	DateTime = {
		now = function()
			return { UnixTimestampMillis = math.floor(os.clock() * 1000), UnixTimestamp = os.time() }
		end,
	},
	task = {
		spawn = task.spawn,
		defer = task.defer,
		delay = task.delay,
		cancel = task.cancel,
		wait = function(seconds)
			return task.wait(seconds or 0)
		end,
	},
	delay = task.delay,
	typeof = function(value)
		return if members[value] then "Instance" else typeof(value)
	end,
}, { __index = host })
function base.loadstring(source, name)
	local ok, body = pcall(loadChunk, source, name, base)
	if ok then
		return body
	end
	return nil, tostring(body)
end
function base.getfenv(target)
	return if type(target) == "function" then cells[target].target else base
end
function base.setfenv(target, environment)
	cells[target].target = environment
	return target
end

local loaded = {}
local function require(module)
	if not loaded[module] then
		local environment = setmetatable({ script = module, require = require }, { __index = base })
		loaded[module] = { loadChunk(module.Source, module:GetFullName(), environment)() }
	end
	return loaded[module][1]
end

local SPEC = [[
local JestGlobals = require(game:GetService("ReplicatedStorage").Packages.JestGlobals)
local Shop = require(script.Parent.Shop)
local describe, test, expect = JestGlobals.describe, JestGlobals.test, JestGlobals.expect
describe("Shop", function()
	test("prices one", function()
		expect(Shop.Price()).toBe(1)
	end)
%s
end)
]]
local SEVEN = [[
	test("prices seven", function()
		expect(Shop.Price()).toBe(7)
	end)
	test("names itself", function()
		expect(script.Name).toBe("Shop.spec")
		expect(Shop.Name).toBe("Shop")
	end)]]
local CONFIG = "return { testMatch = { '**/*.spec' }, injectGlobals = false }\n"
local driver = require(replicated.TestSupport.JestDriver)

-- Failures: three failing tests, a suite that throws and one that does not compile.
local failing = add(replicated, "Folder", "Failing")
add(failing, "ModuleScript", "jest.config", CONFIG)
add(failing, "ModuleScript", "Shop", "return { Price = function() return 1 end }\n")
add(failing, "ModuleScript", "Shop.spec", string.format(SPEC, [[
	test("prices two", function()
		expect(Shop.Price()).toBe(2)
	end)
	test("prices three", function()
		expect(Shop.Price()).toBe(3)
	end)
	test("raises", function()
		error("boom")
	end)]]))
add(failing, "ModuleScript", "Thrown.spec", "error('no shop')\n")
add(failing, "ModuleScript", "Broken.spec", "local x = = 1\n")
driver.RunAsync({ failing }, { runId = "failures" })

-- More failures than the result lists.
local many = add(replicated, "Folder", "Many")
add(many, "ModuleScript", "jest.config", CONFIG)
add(many, "ModuleScript", "Many.spec", [[
local JestGlobals = require(game:GetService("ReplicatedStorage").Packages.JestGlobals)
for index = 1, 40 do
	JestGlobals.test("case " .. index, function()
		JestGlobals.expect(index).toBe(0)
	end)
end
]])
driver.RunAsync({ many }, { runId = "many" })

-- Drafts: the spec and a module two requires deep differ from their stored text.
local modules = add(replicated, "Folder", "Modules")
local config = add(modules, "ModuleScript", "jest.config", CONFIG)
local price = add(modules, "ModuleScript", "Price", "return 1\n")
add(modules, "ModuleScript", "Shop", [[
local price = require(script.Parent.Price)
return { Name = script.Name, Price = function() return price end }
]])
local spec = add(modules, "ModuleScript", "Shop.spec", string.format(SPEC, ""))
drafts[price] = "return 7\n"
drafts[spec] = string.format(SPEC, SEVEN)
drafts[config] = "error('the stored config runs')\n"
driver.RunAsync({ modules }, { runId = "stored" })
driver.RunAsync({ modules }, { runId = "drafts", drafts = true })
drafts[price] = "return = 7\n"
driver.RunAsync({ modules }, { runId = "broken-draft", drafts = true })
drafts[price] = "return 1\r\n"
drafts[spec] = nil
driver.RunAsync({ modules }, { runId = "line-endings", drafts = true })
-- The run without drafts after them must load stored text again.
drafts[price] = "return 7\n"
driver.RunAsync({ modules }, { runId = "stored-again" })
print("SCENARIOS|done")
