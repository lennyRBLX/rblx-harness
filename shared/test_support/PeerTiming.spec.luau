const ReplicatedStorage = game:GetService("ReplicatedStorage")

const JestGlobals = require(ReplicatedStorage.Packages.JestGlobals)
const PeerTiming = require(script.Parent.PeerTiming)

const describe = JestGlobals.describe
const expect = JestGlobals.expect
const test = JestGlobals.test

describe("PeerTiming", function()
	test("summarizes observed latency in milliseconds", function()
		local now = 100
		const timing = PeerTiming.new(function()
			return now
		end)
		for index = 1, 20 do
			const sentAt = PeerTiming.Stamp(timing)
			now += index / 1000
			PeerTiming.Observe(timing, "Pose", sentAt)
		end

		const summary = assert(PeerTiming.Summary(timing, "Pose"), "no samples")
		expect(summary.Count).toBe(20)
		expect(summary.Max).toBeCloseTo(20, 6)
		expect(summary.P95).toBeCloseTo(19, 6)
		expect(summary.P50).toBeCloseTo(10, 6)
		expect(summary.Mean).toBeCloseTo(10.5, 6)
	end)

	test("takes the receive time from the caller", function()
		const timing = PeerTiming.new(function()
			return 0
		end)
		expect(PeerTiming.Observe(timing, "Hit", 5, 5.25)).toBe(0.25)
		expect(PeerTiming.Summary(timing, "Miss")).toBe(nil)
	end)
end)
