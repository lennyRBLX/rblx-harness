-- Publishes bytes under a Studio test driver for paged collection.
const PUBLICATION_ATTRIBUTE = "Publication"
const VERSION_ATTRIBUTE = "Version"
const MAX_BYTES = 16 * 1024 * 1024
const BYTES_ATTRIBUTE = "Bytes"
const PAGE_BYTES = 32768

const HttpService = game:GetService("HttpService")
const RunService = game:GetService("RunService")

const m = {}

-- publics

-- Publish an immutable run under the driver, which owns its lifetime.
function m.Write(driver: Instance, run: string, value: string): ()
	assert(RunService:IsStudio(), "Studio only")
	assert(#run > 0 and #run <= 96 and string.match(run, "^[%w_.:%-]+$"), "invalid artifact run ID")
	assert(#value <= MAX_BYTES, "artifact exceeds 16 MiB")

	local artifacts = driver:FindFirstChild("Artifacts")
	if artifacts then
		assert(artifacts:IsA("Folder"), "Artifacts must be a Folder")
		assert(not artifacts:FindFirstChild(run), "artifact run already exists")
	end

	const entry = Instance.new("Folder")
	entry.Name = run
	const ok, err = pcall(function()
		entry:SetAttribute(VERSION_ATTRIBUTE, 1)
		entry:SetAttribute(BYTES_ATTRIBUTE, #value)
		entry:SetAttribute(PUBLICATION_ATTRIBUTE, HttpService:GenerateGUID(false))
	end)
	if not ok then
		error(err, 0)
	end

	for offset = 1, #value, PAGE_BYTES do
		const page = Instance.new("StringValue")
		const bytes = string.sub(value, offset, offset + PAGE_BYTES - 1)
		page.Name = tostring(math.ceil(offset / PAGE_BYTES))
		page.Value = string.gsub(bytes, ".", function(byte)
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

return m
