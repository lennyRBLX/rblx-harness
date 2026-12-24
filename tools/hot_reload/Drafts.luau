-- Loads a module and everything it requires from editor text in stopped Edit.
-- Each module runs from an unparented copy; Studio's scripts stay as they are.
const HttpService = game:GetService("HttpService")

export type Loaded = { Path: string, Text: string }
export type Reader = {
	Read: (module: ModuleScript) -> string,
	LoadErrorAsync: (name: string) -> string?,
}

const m = {}

-- privates
-- The Instance a require-by-string path names, seen from the module `owner`.
local function locate(owner: Instance, path: string): Instance?
	local current: Instance? = nil
	for index, part in string.split(path, "/") do
		if index > 1 then
			current = if part == ".." then current.Parent else current:FindFirstChild(part)
		elseif part == "." then
			current = owner.Parent
		elseif part == ".." then
			current = owner.Parent and owner.Parent.Parent
		elseif part == "@self" then
			current = owner
		elseif part == "@game" then
			current = game
		end

		if not current then
			break
		end
	end

	return current
end

-- Compile `text` into a function of its own `script` and `require`. The text
-- starts on the first line, so line numbers match the editor.
local function compile(name: string, text: string): (boolean, any)
	const copy = Instance.new("ModuleScript")
	copy.Name = name
	copy.Source = `return function(script, require, ...) {text}\nend`
	return pcall(function()
		return require(copy)
	end)
end

-- publics
-- Load `target` from the text `reader` gives. Returns true and its value, or
-- false and the reason it would not load. `loaded` lists each module in load
-- order and whether its draft or stored text ran.
function m.Load(target: ModuleScript, reader: Reader, loaded: { Loaded }): (boolean, any)
	const values = {}
	const function load(module: ModuleScript): (boolean, any)
		const path = module:GetFullName()
		const held = values[module]
		if held then
			return held.Done, if held.Done then held.Value else `{path} has not finished loading`
		end

		const entry = { Done = false, Value = nil }
		values[module] = entry
		const text = reader.Read(module)
		table.insert(loaded, {
			Path = path,
			Text = if text == module.Source then "stored" else "draft",
		})
		const compiled, body = compile(module.Name, text)
		if not compiled then
			-- A copy with a unique name marks its own line in the output.
			const name = `Draft_{HttpService:GenerateGUID(false)}`
			compile(name, text)
			return false, `{path}:{reader.LoadErrorAsync(name) or ` {body}`}`
		end

		const results = table.pack(body(module, function(wanted: unknown): unknown
			const found = if type(wanted) == "string" then locate(module, wanted) else wanted
			if typeof(found) ~= "Instance" or not found:IsA("ModuleScript") then
				return require(wanted)
			end

			const ready, value = load(found)
			if not ready then
				error(value, 2)
			end

			return value
		end))
		if results.n ~= 1 then
			return false, `{path} did not return exactly one value`
		end

		entry.Done = true
		entry.Value = results[1]
		return true, entry.Value
	end

	return load(target)
end

return m
