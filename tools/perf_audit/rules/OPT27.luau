-- Keep logging and serialization out of per-frame callbacks.
local visitor = require("@std/syntax/visitor")
local syntax = require("../../style_assess/stylelib")
local lib = require("../../replication_audit/lib")
local perframe = require("../perframe")

local name = "OPT27"

local function lint(ast, sourcepath)
	local out = {}
	for _, body in perframe.bodies(ast) do
		local v = visitor.create()
		v.visitExprFunction = function() return false end
		v.visitExprCall = function(call)
			local global = syntax.globalCall(call)
			local head = call.func
			local member = syntax.member(head)
			local subject = if global == "print" or global == "warn" then global
				elseif member == "format" and syntax.global(head.expression, "string") then "string.format"
				elseif member == "JSONEncode" then "JSONEncode"
				else nil
			if subject then
				table.insert(out, lib.violation(name, call.location, subject, "aggregate per-frame data and report outside the callback", sourcepath))
			end
			return true
		end
		visitor.visitBlock(body, v)
	end
	return out
end

return table.freeze({ name = name, lint = lint })
