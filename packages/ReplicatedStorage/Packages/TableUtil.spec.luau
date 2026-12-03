const HELLO_JSON = "{\"hello\":\"world\"}"

const JestGlobals = require(script.Parent.JestGlobals)
const TableUtil = require(script.Parent.TableUtil)

const describe = JestGlobals.describe
const expect = JestGlobals.expect
const test = JestGlobals.test

describe("TableUtil", function()
	describe("Copy (Deep)", function()
		test("Create a deep table copy", function()
			const tbl = { a = { b = { c = { d = 32 } } } }
			const tblCopy = TableUtil.Copy(tbl, true)
			expect(tbl).never.toBe(tblCopy)
			expect(tbl.a).never.toBe(tblCopy.a)
			expect(tblCopy.a.b.c.d).toBe(tbl.a.b.c.d)
		end)
	end)

	describe("Copy (Shallow)", function()
		test("Create a shallow dictionary copy", function()
			const tbl = { a = { b = { c = { d = 32 } } } }
			const tblCopy = TableUtil.Copy(tbl)
			expect(tblCopy).never.toBe(tbl)
			expect(tblCopy.a).toBe(tbl.a)
			expect(tblCopy.a.b.c.d).toBe(tbl.a.b.c.d)
		end)

		test("Create a shallow array copy", function()
			const tbl = { 10, 20, 30, 40 }
			const tblCopy = TableUtil.Copy(tbl)
			expect(tblCopy).never.toBe(tbl)
			expect(tblCopy).toEqual(tbl)
		end)
	end)

	describe("Sync", function()
		test("Sync tables", function()
			const template = { a = 32, b = 64, c = 128, e = { h = 1 } }
			const tblSrc = { a = 32, b = 10, d = 1, e = { h = 2, n = 2 }, f = { x = 10 } }
			const tbl = TableUtil.Sync(tblSrc, template)
			expect(tbl.a).toBe(template.a)
			expect(tbl.b).toBe(10)
			expect(tbl.c).toBe(template.c)
			expect(tbl.d).toBeNil()
			expect(tbl.e.h).toBe(2)
			expect(tbl.e.n).toBeNil()
			expect(tbl.f).toBeNil()
		end)
	end)

	describe("Reconcile", function()
		test("Reconcile table", function()
			const template = {
				kills = 0,
				deaths = 0,
				xp = 10,
				stuff = {},
				stuff2 = "abc",
				stuff3 = { "data" },
			}
			const data = {
				kills = 10,
				deaths = 4,
				stuff = { "abc", "xyz" },
				extra = 5,
				stuff2 = { abc = 10 },
				stuff3 = true,
			}
			const reconciled = TableUtil.Reconcile(data, template)
			expect(reconciled).never.toBe(data)
			expect(reconciled).never.toBe(template)
			expect(reconciled.kills).toBe(10)
			expect(reconciled.deaths).toBe(4)
			expect(reconciled.xp).toBe(10)
			expect(reconciled.stuff[1]).toBe("abc")
			expect(reconciled.stuff[2]).toBe("xyz")
			expect(reconciled.extra).toBe(5)
			expect(type(reconciled.stuff2)).toBe("table")
			expect(reconciled.stuff2).never.toBe(data.stuff2)
			expect(reconciled.stuff2.abc).toBe(10)
			expect(type(reconciled.stuff3)).toBe("boolean")
			expect(reconciled.stuff3).toBe(true)
		end)
	end)

	describe("SwapRemove", function()
		test("Swap remove index", function()
			const tbl = { 1, 2, 3, 4, 5 }
			TableUtil.SwapRemove(tbl, 3)
			expect(#tbl).toBe(4)
			expect(tbl[3]).toBe(5)
		end)
	end)

	describe("SwapRemoveFirstValue", function()
		test("Swap remove first value given", function()
			const tbl = { "hello", "world", "goodbye", "planet" }
			TableUtil.SwapRemoveFirstValue(tbl, "world")
			expect(#tbl).toBe(3)
			expect(tbl[2]).toBe("planet")
		end)
	end)

	describe("Map", function()
		test("Map table", function()
			const tbl = {
				{ FirstName = "John", LastName = "Doe" },
				{ FirstName = "Jane", LastName = "Smith" },
			}
			const tblMapped = TableUtil.Map(tbl, function(person)
				return person.FirstName .. " " .. person.LastName
			end)
			expect(tblMapped[1]).toBe("John Doe")
			expect(tblMapped[2]).toBe("Jane Smith")
		end)
	end)

	describe("Filter", function()
		test("Filter table", function()
			const tbl = { 10, 20, 30, 40, 50, 60, 70, 80, 90 }
			const tblFiltered = TableUtil.Filter(tbl, function(n)
				return (n >= 30 and n <= 60)
			end)
			expect(#tblFiltered).toBe(4)
			expect(tblFiltered[1]).toBe(30)
			expect(tblFiltered[#tblFiltered]).toBe(60)
		end)
	end)

	describe("Reduce", function()
		test("Reduce table with numbers", function()
			const tbl = { 1, 2, 3, 4, 5 }
			const reduced = TableUtil.Reduce(tbl, function(accum, value)
				return accum + value
			end)
			expect(reduced).toBe(15)
		end)

		test("Reduce table", function()
			const tbl = { { Score = 10 }, { Score = 20 }, { Score = 30 } }
			const reduced = TableUtil.Reduce(tbl, function(accum, value)
				return accum + value.Score
			end, 0)
			expect(reduced).toBe(60)
		end)

		test("Reduce table with initial value", function()
			const tbl = { { Score = 10 }, { Score = 20 }, { Score = 30 } }
			const reduced = TableUtil.Reduce(tbl, function(accum, value)
				return accum + value.Score
			end, 40)
			expect(reduced).toBe(100)
		end)

		test("Reduce functions", function()
			local function square(x)
				return x * x
			end

			local function double(x)
				return x * 2
			end
			const func = TableUtil.Reduce({ square, double }, function(a, b)
				return function(x)
					return a(b(x))
				end
			end)
			const result = func(10)
			expect(result).toBe(400)
		end)
	end)

	describe("Assign", function()
		test("Assign tables", function()
			const target = { a = 32, x = 100 }
			const t1 = { b = 64, c = 128 }
			const t2 = { a = 10, c = 100, d = 200 }
			const tbl = TableUtil.Assign(target, t1, t2)
			expect(tbl.a).toBe(10)
			expect(tbl.b).toBe(64)
			expect(tbl.c).toBe(100)
			expect(tbl.d).toBe(200)
			expect(tbl.x).toBe(100)
		end)
	end)

	describe("Extend", function()
		test("Extend tables", function()
			const tbl = { "a", "b", "c" }
			const extension = { "d", "e", "f" }
			const extended = TableUtil.Extend(tbl, extension)
			expect(table.concat(extended)).toBe("abcdef")
		end)
	end)

	describe("Reverse", function()
		test("Create a table in reverse", function()
			const tbl = { 1, 2, 3 }
			const tblRev = TableUtil.Reverse(tbl)
			expect(table.concat(tblRev)).toBe("321")
		end)
	end)

	describe("Shuffle", function()
		test("Shuffle a table", function()
			const tbl = { 1, 2, 3, 4, 5 }
			expect(function()
				TableUtil.Shuffle(tbl)
			end).never.toThrow()
		end)
	end)

	describe("Sample", function()
		test("Sample a table", function()
			const tbl = { 1, 2, 3, 4, 5 }
			const sample = TableUtil.Sample(tbl, 3)
			expect(#sample).toBe(3)
		end)
	end)

	describe("Flat", function()
		test("Flatten table", function()
			const tbl = { 1, 2, 3, { 4, 5, { 6, 7 } } }
			const tblFlat = TableUtil.Flat(tbl, 3)
			expect(table.concat(tblFlat)).toBe("1234567")
		end)
	end)

	describe("FlatMap", function()
		test("Map and flatten table", function()
			const tbl = { 1, 2, 3, 4, 5, 6, 7 }
			const tblFlat = TableUtil.FlatMap(tbl, function(n)
				return { n, n * 2 }
			end)
			expect(table.concat(tblFlat)).toBe("12243648510612714")
		end)
	end)

	describe("Keys", function()
		test("Give all keys of table", function()
			const tbl = { a = 1, b = 2, c = 3 }
			const keys = TableUtil.Keys(tbl)
			expect(#keys).toBe(3)
			expect(table.find(keys, "a")).toBeTruthy()
			expect(table.find(keys, "b")).toBeTruthy()
			expect(table.find(keys, "c")).toBeTruthy()
		end)
	end)

	describe("Values", function()
		test("Give all values of table", function()
			const tbl = { a = 1, b = 2, c = 3 }
			const values = TableUtil.Values(tbl)
			expect(#values).toBe(3)
			expect(table.find(values, 1)).toBeTruthy()
			expect(table.find(values, 2)).toBeTruthy()
			expect(table.find(values, 3)).toBeTruthy()
		end)
	end)

	describe("Find", function()
		test("Find item in array", function()
			const tbl = { 10, 20, 30 }
			const item, index = TableUtil.Find(tbl, function(value)
				return (value == 20)
			end)
			expect(item).toBeTruthy()
			expect(index).toBe(2)
			expect(item).toBe(20)
		end)

		test("Find item in dictionary", function()
			const tbl = { { Score = 10 }, { Score = 20 }, { Score = 30 } }
			const item, index = TableUtil.Find(tbl, function(value)
				return (value.Score == 20)
			end)
			expect(item).toBeTruthy()
			expect(index).toBe(2)
			expect(item.Score).toBe(20)
		end)
	end)

	describe("Every", function()
		test("See every value is above 20", function()
			const tbl = { 21, 40, 200 }
			const every = TableUtil.Every(tbl, function(n)
				return (n > 20)
			end)
			expect(every).toBe(true)
		end)

		test("See every value is not above 20", function()
			const tbl = { 20, 40, 200 }
			const every = TableUtil.Every(tbl, function(n)
				return (n > 20)
			end)
			expect(every).never.toBe(true)
		end)
	end)

	describe("Some", function()
		test("See some value is above 20", function()
			const tbl = { 5, 40, 1 }
			const every = TableUtil.Some(tbl, function(n)
				return (n > 20)
			end)
			expect(every).toBe(true)
		end)

		test("See some value is not above 20", function()
			const tbl = { 5, 15, 1 }
			const every = TableUtil.Some(tbl, function(n)
				return (n > 20)
			end)
			expect(every).never.toBe(true)
		end)
	end)

	describe("Truncate", function()
		test("Truncate an array", function()
			const t1 = { 1, 2, 3, 4, 5 }
			const t2 = TableUtil.Truncate(t1, 3)
			expect(#t2).toBe(3)
			expect(t2[1]).toBe(t1[1])
			expect(t2[2]).toBe(t1[2])
			expect(t2[3]).toBe(t1[3])
		end)

		test("Truncate an array with out of bounds sizes", function()
			const t1 = { 1, 2, 3, 4, 5 }
			expect(function()
				TableUtil.Truncate(t1, -1)
			end).never.toThrow()
			expect(function()
				TableUtil.Truncate(t1, #t1 + 1)
			end).never.toThrow()
			const t2 = TableUtil.Truncate(t1, #t1 + 10)
			expect(#t2).toBe(#t1)
			expect(t2).never.toBe(t1)
		end)
	end)

	describe("Lock", function()
		test("Lock a table", function()
			const t = { abc = { xyz = { num = 32 } } }
			expect(function()
				t.abc.xyz.num = 64
			end).never.toThrow()
			const t2 = TableUtil.Lock(t)
			expect(t.abc.xyz.num).toBe(64)
			expect(t).toBe(t2)
			expect(function()
				t.abc.xyz.num = 10
			end).toThrow()
		end)
	end)

	describe("Zip", function()
		test("Zip arrays together", function()
			expect.assertions(16)
			const t1 = { 1, 2, 3, 4, 5 }
			const t2 = { 9, 8, 7, 6, 5 }
			const t3 = { 1, 1, 1, 1, 1 }
			local lastIndex = 0
			for i, v in TableUtil.Zip(t1, t2, t3) do
				lastIndex = i
				expect(v[1]).toBe(t1[i])
				expect(v[2]).toBe(t2[i])
				expect(v[3]).toBe(t3[i])
			end
			expect(lastIndex).toBe(math.min(#t1, #t2, #t3))
		end)

		test("Zip arrays of different lengths together", function()
			expect.assertions(10)
			const t1 = { 1, 2, 3, 4, 5 }
			const t2 = { 9, 8, 7, 6 }
			const t3 = { 1, 1, 1 }
			local lastIndex = 0
			for i, v in TableUtil.Zip(t1, t2, t3) do
				lastIndex = i
				expect(v[1]).toBe(t1[i])
				expect(v[2]).toBe(t2[i])
				expect(v[3]).toBe(t3[i])
			end
			expect(lastIndex).toBe(math.min(#t1, #t2, #t3))
		end)

		test("Zip maps together", function()
			expect.assertions(9)
			const t1 = { a = 10, b = 20, c = 30 }
			const t2 = { a = 100, b = 200, c = 300 }
			const t3 = { a = 3000, b = 2000, c = 3000 }
			for k, v in TableUtil.Zip(t1, t2, t3) do
				expect(v[1]).toBe(t1[k])
				expect(v[2]).toBe(t2[k])
				expect(v[3]).toBe(t3[k])
			end
		end)

		test("Zip maps of different keys together", function()
			expect.assertions(9)
			const t1 = { a = 10, b = 20, c = 30, d = 40 }
			const t2 = { a = 100, b = 200, c = 300, z = 10 }
			const t3 = { a = 3000, b = 2000, c = 3000, x = 0 }
			for k, v in TableUtil.Zip(t1, t2, t3) do
				expect(v[1]).toBe(t1[k])
				expect(v[2]).toBe(t2[k])
				expect(v[3]).toBe(t3[k])
			end
		end)
	end)

	describe("IsEmpty", function()
		test("Detect that table is empty", function()
			const tbl = {}
			const isEmpty = TableUtil.IsEmpty(tbl)
			expect(isEmpty).toBe(true)
		end)

		test("Detect that array is not empty", function()
			const tbl = { 10, 20, 30 }
			const isEmpty = TableUtil.IsEmpty(tbl)
			expect(isEmpty).toBe(false)
		end)

		test("Detect that dictionary is not empty", function()
			const tbl = { a = 10, b = 20, c = 30 }
			const isEmpty = TableUtil.IsEmpty(tbl)
			expect(isEmpty).toBe(false)
		end)
	end)

	describe("JSON", function()
		test("Encode json", function()
			const tbl = { hello = "world" }
			const json = TableUtil.EncodeJSON(tbl)
			expect(json).toBe(HELLO_JSON)
		end)

		test("Decode json", function()
			const tbl = TableUtil.DecodeJSON(HELLO_JSON)
			expect(tbl).toEqual({ hello = "world" })
		end)
	end)
end)
