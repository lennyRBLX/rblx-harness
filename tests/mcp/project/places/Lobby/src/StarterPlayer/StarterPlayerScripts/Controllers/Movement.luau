--!strict
local Movement = {}

export type Waypoint = {
    position: Vector3,
}
type Speed = number

-- Predict arrival between checkpoints at the current speed.
function Movement:TravelSeconds(distance: number, speed: Speed): number
    local function clampSpeed(value: number): number
        return math.max(value, 1)
    end
    return distance / clampSpeed(speed)
end

return Movement
