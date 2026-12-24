-- HRD: a module and its requires run from editor text in stopped Edit; doubles, not engine
-- evidence.
return function(Harness)
	local Doubles = Harness.Doubles
	local game, log = Doubles.place("Edit")
	local engine = Doubles.engine(game, {})
	local load = Doubles.loader(Harness, engine, log)
	local storage = game.ReplicatedStorage
	local function module(name, stored, draft)
		return Doubles.new("ModuleScript", name, storage, { Source = stored, Draft = draft })
	end
	local shop = module(
		"Shop",
		"return { Total = function() return 'stored' end }",
		[[--!strict
const Prices = require(script.Parent.Prices)
const Again = require("./Prices")
export type Price = number
const m = {}
function m.Total(count: Price, extra: Price?)
	return Prices.Base * count, extra == nil, Prices == Again
end
function m:IsSelf()
	return self == m
end
return m]]
	)
	module("Prices", "return { Base = 10 }")
	module("Broken", "return {}", "local m = {}\nlocal = 3\nreturn m")
	module("Uses", "return { Run = require(script.Parent.Broken) }")
	module("Loop", "return require(script.Parent.Loop)")
	module("Raises", "return {}", "return { Run = function()\n\terror('boom')\nend }")
	local function command(name)
		return Harness.Command(name, engine, load)
	end

	-- The draft runs, not the stored text. Each module loads once and names its text.
	local total = command("total")
	assert(total.Status == "Returned", total.Message)
	assert(total.Count == 3 and total.Values["1"] == 30)
	assert(total.Values["2"] == true and total.Values["3"] == true)
	assert(#total.Modules == 2)
	assert(total.Modules[1].Path == "ReplicatedStorage.Shop" and total.Modules[1].Text == "draft")
	assert(total.Modules[2].Path == "ReplicatedStorage.Prices" and total.Modules[2].Text == "stored")
	assert(command("method").Values["1"] == true)
	assert(string.find(shop.Source, "stored") and #storage:GetChildren() == 6)
	print("HRD draft pass")

	-- A module that does not compile is named with its line, also when another requires it.
	local broken = command("broken")
	assert(broken.Status == "Failed", broken.Status)
	assert(string.find(broken.Message, "ReplicatedStorage.Broken:2: Expected", 1, true), broken.Message)
	local uses = command("uses")
	assert(string.find(uses.Message, "ReplicatedStorage.Broken:2: Expected", 1, true), uses.Message)
	local loop = command("loop")
	assert(string.find(loop.Message, "Loop has not finished loading"), loop.Message)
	local raises = command("raises")
	assert(string.find(raises.Message, "Raises:2: boom"), raises.Message)
	print("HRD failure pass")

	-- It refuses a running datamodel.
	engine.game = Doubles.place("Server")
	local ran, refusal = pcall(command, "total")
	assert(not ran and string.find(tostring(refusal), "Select stopped Edit"), tostring(refusal))
	print("HRD pass")
end
