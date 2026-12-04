-- Publishes bytes under a Studio test driver for paged collection.
local HttpService = game:GetService("HttpService")
local RunService = game:GetService("RunService")

local PAGE_BYTES = 32768
local MAX_BYTES = 16 * 1024 * 1024

local Artifact = {}

-- Publish an immutable run under the driver, which owns its lifetime.
function Artifact.Write(driver: Instance, run: string, value: string): ()
	assert(RunService:IsStudio(), "Studio only")
	assert(#run > 0 and #run <= 96 and string.match(run, "^[%w_.:%-]+$"), "invalid artifact run ID")
	assert(#value <= MAX_BYTES, "artifact exceeds 16 MiB")

	local artifacts = driver:FindFirstChild("Artifacts")
	assert(not artifacts or artifacts:IsA("Folder"), "Artifacts must be a Folder")
	assert(not artifacts or not artifacts:FindFirstChild(run), "artifact run already exists")

	local entry = Instance.new("Folder")
	entry.Name = run
	entry:SetAttribute("Version", 1)
	entry:SetAttribute("Bytes", #value)
	entry:SetAttribute("Publication", HttpService:GenerateGUID(false))
	for offset = 1, #value, PAGE_BYTES do
		local page = Instance.new("StringValue")
		page.Name = tostring(math.ceil(offset / PAGE_BYTES))
		page.Value = string.gsub(string.sub(value, offset, offset + PAGE_BYTES - 1), ".", function(byte)
			return string.format("%02x", string.byte(byte))
		end)
		page.Parent = entry
	end

	if artifacts then
		entry.Parent = artifacts
	else
		artifacts = Instance.new("Folder")
		artifacts.Name = "Artifacts"
		entry.Parent = artifacts
		artifacts.Parent = driver
	end
end

return Artifact
