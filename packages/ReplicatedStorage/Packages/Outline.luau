-- Shared outline Highlight for a single model or part.
local Highlight = Instance.new("Highlight")
Highlight.FillTransparency = 1
Highlight.DepthMode = Enum.HighlightDepthMode.Occluded
Highlight.Name = "Outline"
Highlight.Parent = workspace.Terrain

-- Toggles the outline on the target, or forces it on when value is true.
return function(new: Model | BasePart, value: boolean?): ()
	if Highlight.Adornee == new and not value then
		Highlight.Adornee = nil
	else
		Highlight.Adornee = new
	end
end