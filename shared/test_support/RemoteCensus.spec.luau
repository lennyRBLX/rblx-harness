const ReplicatedStorage = game:GetService("ReplicatedStorage")

const JestGlobals = require(ReplicatedStorage.Packages.JestGlobals)
const RemoteCensus = require(script.Parent.RemoteCensus)

const describe = JestGlobals.describe
const expect = JestGlobals.expect
const test = JestGlobals.test

describe("RemoteCensus", function()
	test("flags unreliable sends over 900 bytes only", function()
		const census = RemoteCensus.new()
		RemoteCensus.Record(census, "Under", 899, true)
		RemoteCensus.Record(census, "At", 900, true)
		RemoteCensus.Record(census, "Over", 901, true)
		RemoteCensus.Record(census, "Reliable", 901)
		const rows = RemoteCensus.Report(census)
		expect(#rows).toBe(4)
		expect(rows[1].Name).toBe("At")
		expect(rows[1].Flagged).toBe(false)
		expect(rows[2].Name).toBe("Over")
		expect(rows[2].Flagged).toBe(true)
		expect(rows[2].Over).toBe(1)
		expect(rows[3].Name).toBe("Reliable")
		expect(rows[3].Flagged).toBe(false)
		expect(rows[4].Name).toBe("Under")
		expect(rows[4].Flagged).toBe(false)
	end)

	test("reports count, peak, mean and p95 per remote", function()
		local now = 5
		const census = RemoteCensus.new(1000, function()
			return now
		end)
		for size = 1, 20 do
			RemoteCensus.Record(census, "Pose", size * 10, true)
			now += 0.25
		end

		const row = RemoteCensus.Report(census)[1]
		expect(row.Count).toBe(20)
		expect(row.Peak).toBe(200)
		expect(row.Mean).toBe(105)
		expect(row.P95).toBe(190)
		expect(row.Flagged).toBe(false)
		expect(row.PerSecond).toBe(4)

		RemoteCensus.Record(census, "Once", 10)
		expect(RemoteCensus.Report(census)[1].PerSecond).toBe(nil)
	end)

	test("measures buffers and strings", function()
		expect(RemoteCensus.Size(buffer.create(900))).toBe(900)
		expect(RemoteCensus.Size("abc")).toBe(3)
		const _, exactLabel = RemoteCensus.Size("abc")
		expect(exactLabel).toBe(nil)

		const one, oneLabel = RemoteCensus.Size(5)
		expect(one).toBe(9)
		expect(oneLabel).toBe("estimate")
		const three, threeLabel = RemoteCensus.Size({ 1, 2, 3 })
		expect(three).toBe(27)
		expect(threeLabel).toBe("estimate")

		for _, payload in { true, { 1, "a" }, { x = 1 }, { { 1 } } } :: { any } do
			const ok = pcall(RemoteCensus.Size, payload)
			expect(ok).toBe(false)
		end
		const nilOk = pcall(RemoteCensus.Size, nil :: any)
		expect(nilOk).toBe(false)
	end)
end)
