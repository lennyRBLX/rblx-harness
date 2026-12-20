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
		const census = RemoteCensus.new(1000)
		for size = 1, 20 do
			RemoteCensus.Record(census, "Pose", size * 10, true)
		end

		const row = RemoteCensus.Report(census)[1]
		expect(row.Count).toBe(20)
		expect(row.Peak).toBe(200)
		expect(row.Mean).toBe(105)
		expect(row.P95).toBe(190)
		expect(row.Flagged).toBe(false)
	end)

	test("measures buffers and strings", function()
		expect(RemoteCensus.Size(buffer.create(900))).toBe(900)
		expect(RemoteCensus.Size("abc")).toBe(3)
	end)
end)
