-- HRL: probe files, GUI targets and watches in a running client; doubles, not engine evidence.
return function(Harness)
	local Doubles = Harness.Doubles
	local game, log = Doubles.place("Client")
	local threads = {}
	local engine = Doubles.engine(game, threads)
	local shop = { Count = 0 }
	function shop:Buy(amount)
		self.Count += amount
		return self.Count
	end
	local storage = game.ReplicatedStorage
	local load = Doubles.loader(Harness, engine, log, {
		[Doubles.new("ModuleScript", "Shop", storage)] = shop,
	})
	local function command(name)
		return Harness.Command(name, engine, load)
	end
	command("bootstrap")
	local scripts = game.Players.LocalPlayer.PlayerScripts
	local root = scripts["__HarnessHotReload_HRL"]
	Harness.Load(root.Runner, engine, load)

	-- The files share one scope in order, read Config and reach the live singleton.
	local ran = command("run")
	assert(ran.Status == "Returned", ran.Message)
	assert(ran.Count == 2 and ran.Values["1"] == 7 and ran.Values["2"] == "ab")
	assert(shop.Count == 7)
	-- Errors keep the line in the joined module, which the harness maps to a file.
	local broken = command("broken")
	assert(broken.Status == "Failed", broken.Status)
	print(`HRL broken {broken.Message}`)
	local syntax = command("syntax")
	assert(syntax.Status == "Failed", syntax.Status)
	print(`HRL syntax {syntax.Message}`)
	-- A probe module lives as long as its call record, so the bridge holds at most 24.
	local function probes()
		local count = 0
		for _, child in root:GetChildren() do
			count += if string.find(child.Name, "^__HotRun_") then 1 else 0
		end
		return count
	end
	assert(probes() == 3)
	assert(not pcall(command, "run"), "a reused RequestId must refuse")
	assert(probes() == 3, "a refused run leaves no module")
	for index = 1, 30 do
		root.Command:Invoke({
			Action = "Invoke",
			Session = "HRL",
			RequestId = `fill-{index}`,
			Target = Doubles.new("ModuleScript", `__HotRun_{index}`, root, {
				Source = "return { Run = function() return 1 end }",
			}),
			Member = "Run",
			Method = false,
			Args = {},
			ArgCount = 0,
		})
	end
	assert(probes() == 24, `{probes()} probe modules`)
	print("HRL run pass")

	local gui = game.Players.LocalPlayer.PlayerGui
	local function object(class, name, parent, x, y, width, height, extra)
		local made = Doubles.new(class, name, parent, {
			AbsolutePosition = { X = x, Y = y },
			AbsoluteSize = { X = width, Y = height },
			Visible = true,
			Active = true,
			Interactable = true,
			ClipsDescendants = false,
			ContentText = "",
		})
		for key, value in extra or {} do
			rawset(made, key, value)
		end
		return made
	end
	local menu = Doubles.new("ScreenGui", "Menu", gui, { Enabled = true })
	local list = object("ScrollingFrame", "List", menu, 100, 100, 200, 100, { ClipsDescendants = true })
	object("TextButton", "Buy", list, 110, 150, 100, 100, { ContentText = "Buy now" })
	object("TextButton", "Below", list, 110, 300, 100, 100)
	local hidden = object("Frame", "Hidden", menu, 0, 0, 100, 100, { Visible = false })
	object("TextButton", "Inside", hidden, 0, 0, 50, 50)
	object("TextButton", "Idle", menu, 0, 0, 50, 50, { Active = false })
	object("TextButton", "Locked", menu, 0, 0, 50, 50, { Interactable = false })
	object("TextLabel", "Title", menu, 0, 0, 50, 50, { ContentText = "Buy" })
	local close = object("ImageButton", "Close", menu, 700, -58, 200, 58)
	object("TextLabel", "Icon", close, 700, -58, 100, 58, { ContentText = "X" })
	object("TextBox", "Search", menu, 10, 400, 100, 20, { PlaceholderText = "Find an item" })
	object("TextButton", "Unseen", Doubles.new("ScreenGui", "Off", gui, { Enabled = false }), 0, 0, 9, 9)
	object("TextButton", "InWorld", Doubles.new("BillboardGui", "Sign", gui, { Enabled = true }), 0, 0, 9, 9)

	local listed = command("gui")
	local names = {}
	for _, item in listed.Items do
		table.insert(names, `{item.Path[#item.Path]}={item.Class}:{item.Text}`)
	end
	local shown = table.concat(names, ",")
	assert(shown == "Buy=TextButton:Buy now,Close=ImageButton:X,Search=TextBox:Find an item", shown)
	assert(listed.Total == 3 and listed.Next == nil)
	-- The point is the centre of the part left after clipping. Screenshots add the inset.
	local buy = listed.Items[1]
	assert(table.concat(buy.Path, "/") == "Players/Player1/PlayerGui/Menu/List/Buy")
	assert(buy.Input.X == 160 and buy.Input.Y == 175)
	assert(buy.Screenshot.X == 160 and buy.Screenshot.Y == 233)
	assert(listed.Items[2].Input.X == 750 and listed.Items[2].Input.Y == -29)
	assert(listed.Items[2].Screenshot.Y == 29)
	-- The filter reads text and path in any case; pages follow Next.
	local filtered = command("gui_filter")
	assert(filtered.Total == 1 and filtered.Items[1].Path[6] == "Buy")
	local page = command("gui_page")
	assert(#page.Items == 1 and page.Items[1].Class == "ImageButton")
	assert(page.Total == 3 and page.Next == 2)
	print("HRL gui pass")

	local door = Doubles.new("Part", "Door", storage, { Touched = Doubles.signal(), Open = false })
	local added = command("watch")
	assert(added.Added == 3 and added.Listeners == 3)
	door.Touched:Fire(storage.Shop, 3)
	Doubles.set(door, "Open", true)
	door:SetAttribute("Locked", "yes")
	local record = command("watch_read")
	assert(#record.Events == 3 and record.Next == 3 and record.More == 0 and record.Dropped == 0)
	local first, second, third = record.Events[1], record.Events[2], record.Events[3]
	assert(first.Kind == "Signal" and first.Name == "Touched")
	assert(first.Path == "ReplicatedStorage.Door")
	assert(first.Values["1"].Instance == "ReplicatedStorage.Shop" and first.Values["2"] == 3)
	assert(second.Kind == "Property" and second.Values["1"] == true)
	assert(third.Kind == "Attribute" and third.Values["1"] == "yes")
	assert(first.Time < second.Time and second.Time < third.Time)
	local paged = command("watch_page")
	assert(#paged.Events == 1 and paged.Events[1].Index == 2 and paged.Next == 2 and paged.More == 1)
	-- A name the target lacks refuses and connects nothing.
	assert(not pcall(command, "watch_missing"))
	assert(command("watch_read").Listeners == 3)
	-- The buffer keeps the newest 512 events and counts the ones it lost.
	for index = 1, 600 do
		door.Touched:Fire(index)
	end
	local full = command("watch_read")
	assert(full.Dropped == 603 - 512 and full.Events[1].Index == 92 and #full.Events == 100)
	-- Stop disconnects and still returns the record.
	local stopped = command("watch_stop")
	assert(stopped.Listeners == 0 and #stopped.Events == 100)
	assert(door.Touched:Count() == 0)
	-- A bridge that left the game disconnects at its next event, or at once when destroyed.
	command("watch")
	root.Parent = nil
	door.Touched:Fire("late")
	assert(door.Touched:Count() == 0)
	root.Parent = scripts
	assert(command("watch_read").Dropped == full.Dropped, "an event after teardown was recorded")
	command("watch")
	root:Destroy()
	assert(door.Touched:Count() == 0)
	print("HRL watch pass")
end
