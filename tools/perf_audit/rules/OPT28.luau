-- Avoid paying upload costs for per-frame animation seeks and speed changes.
local syntax = require("../../style_assess/stylelib")
local lib = require("../../replication_audit/lib")
local perframe = require("../perframe")

local name = "OPT28"
local REMEDY = "Seeking or changing speed every frame adds about 2–4 KB/s of upload per track. Seek only tracks that carry weight."

local function lint(ast, sourcepath)
	local out = {}
	local function report(node, member)
		table.insert(out, lib.violation(name, node.location, member .. " per frame", REMEDY, sourcepath))
	end
	for _, body in perframe.bodies(ast) do
		syntax.walk(body, {
			visitExprFunction = function() return false end,
			visitStatAssign = function(stat)
				for _, pair in stat.variables do
					if syntax.member(pair.node) == "TimePosition" then report(pair.node, "TimePosition") end
				end
			end,
			visitExprCall = function(call)
				if syntax.methodCall(call) == "AdjustSpeed" then report(call, "AdjustSpeed") end
			end,
		})
	end
	return out
end

return table.freeze({ name = name, lint = lint })
