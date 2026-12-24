-- Lists the buttons and text boxes the local player can click on screen, with
-- the points to click in input and in screenshot coordinates.
const PAGE_LIMIT = 200
const PAGE = 50

const GuiService = game:GetService("GuiService")
const Players = game:GetService("Players")

export type Request = { Filter: string?, Offset: number?, Limit: number? }
type Area = { Left: number, Top: number, Right: number, Bottom: number }
export type Page = { Items: { Target }, Total: number, Next: number? }
type Point = { X: number, Y: number }

export type Target = {
	Path: { string },
	Class: string,
	Text: string,
	Input: Point,
	Screenshot: Point,
}

const m = {}

-- privates
local function overlap(area: Area, object: GuiObject): Area?
	const position, size = object.AbsolutePosition, object.AbsoluteSize
	const left, top = math.max(area.Left, position.X), math.max(area.Top, position.Y)
	const right = math.min(area.Right, position.X + size.X)
	const bottom = math.min(area.Bottom, position.Y + size.Y)
	if right <= left or bottom <= top then
		return nil
	end

	return { Left = left, Top = top, Right = right, Bottom = bottom }
end

local function clickable(object: GuiObject): boolean
	if object:IsA("GuiButton") then
		return object.Active and object.Interactable
	end

	return object:IsA("TextBox") and object.Interactable
end

-- What the object shows: its own text, or its first visible label's.
local function caption(object: GuiObject): string
	if object:IsA("TextBox") and object.ContentText == "" then
		return object.PlaceholderText
	elseif not object:IsA("ImageButton") and object.ContentText ~= "" then
		return object.ContentText
	end

	for _, item in object:GetDescendants() do
		if item:IsA("TextLabel") and item.Visible and item.ContentText ~= "" then
			return item.ContentText
		end
	end

	return ""
end

local function pathOf(object: Instance): { string }
	const names = {}
	local current: Instance? = object
	while current and current ~= game do
		table.insert(names, 1, current.Name)
		current = current.Parent
	end

	return names
end

local function matches(target: Target, filter: string): boolean
	return string.find(string.lower(target.Text), filter, 1, true) ~= nil
		or string.find(string.lower(table.concat(target.Path, "/")), filter, 1, true) ~= nil
end

-- publics
-- One page of the clickable objects whose text or `/`-joined path holds
-- `Filter`, in tree order. The point is the centre of the part on screen,
-- after clipping. Input coordinates start below the top bar; screenshots
-- include it.
function m.List(request: Request): Page
	-- The whole screen in input coordinates; its corner is minus the inset.
	const screen = GuiService:GetInsetArea(Enum.ScreenInsets.None)
	const filter = string.lower(request.Filter or "")
	const found = {}
	const function visit(instance: Instance, area: Area)
		local inner = area
		if instance:IsA("GuiObject") then
			const shown = if instance.Visible then overlap(area, instance) else nil
			if shown and clickable(instance) then
				const x = math.floor((shown.Left + shown.Right) / 2)
				const y = math.floor((shown.Top + shown.Bottom) / 2)
				const target = {
					Path = pathOf(instance),
					Class = instance.ClassName,
					Text = caption(instance),
					Input = { X = x, Y = y },
					Screenshot = { X = x - screen.Min.X, Y = y - screen.Min.Y },
				}
				if matches(target, filter) then
					table.insert(found, target)
				end
			end

			if not instance.Visible or (instance.ClipsDescendants and not shown) then
				return
			elseif instance.ClipsDescendants then
				inner = shown
			end
		elseif instance:IsA("LayerCollector") then
			if not instance:IsA("ScreenGui") or not instance.Enabled then
				return
			end
		end

		for _, child in instance:GetChildren() do
			visit(child, inner)
		end
	end
	visit(Players.LocalPlayer.PlayerGui, {
		Left = screen.Min.X,
		Top = screen.Min.Y,
		Right = screen.Max.X,
		Bottom = screen.Max.Y,
	})

	const offset = request.Offset or 0
	const last = math.min(#found, offset + math.min(request.Limit or PAGE, PAGE_LIMIT))
	return {
		Items = table.move(found, offset + 1, last, 1, {}),
		Total = #found,
		Next = if last < #found then last else nil,
	}
end

return m
