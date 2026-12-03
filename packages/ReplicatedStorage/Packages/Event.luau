-- Remote creation on the server and remote lookup on the client.
local ReplicatedStorage = game:GetService("ReplicatedStorage")
local RunService = game:GetService("RunService")

local Events = ReplicatedStorage:WaitForChild("Events")

local function serverCreate(f, class)
	local event
	if class == "UnreliableRemoteEvent" then
		event = Instance.new("UnreliableRemoteEvent")
	elseif class == true or class == "RemoteFunction" then
		event = Instance.new("RemoteFunction")
	else
		assert(class == nil or class == false or class == "RemoteEvent", "unknown Event class")
		event = Instance.new("RemoteEvent")
	end

	if f then
		if event:IsA("RemoteFunction") then
			event.OnServerInvoke = f
		else
			event.OnServerEvent:Connect(f)
		end
	end

	return event
end

local function clientGet(service, name)
	local folder = Events:WaitForChild(service, 3)
	if not folder then
		warn("Event | FAILED TO FIND SERVICE FOLDER '" .. service, "' IN ReplicatedStorage.Events")
		return nil
	end
	
	local event = folder:WaitForChild(name, 0.01)
	if not event then
		warn("Event | FAILED TO FIND SERVICE EVENT '" .. name .. "' in " .. folder:GetFullName())
	end
	
	return event
end

return RunService:IsServer() and serverCreate or clientGet
