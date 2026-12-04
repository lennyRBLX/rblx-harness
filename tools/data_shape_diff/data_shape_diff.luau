-- data_shape_diff — one verdict, ALLOW or BLOCK. Schema changes are reported
-- directly; only configured hard boundaries block. The baseline is the
-- current Default module in Studio, not git.
--
--   lute run data_shape_diff.luau --loopback <url>
--
-- GET <url>/input returns JSON with baseline, proposed and proposed_path texts
-- and a migrations list of {path, source}.
--
--   retype              ALLOW + compatibility note
--   add                 ALLOW — backfilled from the template
--   drop                ALLOW + migration note
--   non-literal default BLOCK at serialization boundary       [R GATE1]
--   per-place fork      BLOCK                                 [R DATA5]
--   value change        ALLOW
--
-- The generated export type block is not diffed — it is derived from the
-- shape being compared. Fails closed.
local json = require("@std/json")
local luau = require("@std/luau")
local net = require("@std/net")
local process = require("@std/process")
local syntax = require("@std/syntax")
local visitor = require("@std/syntax/visitor")

local ARGS = { ... }
assert(ARGS[2] == "--loopback" and ARGS[3], "usage: lute run data_shape_diff.luau --loopback <url>")
local response = net.request(ARGS[3] .. "/input")
assert(response.ok, "loopback input unavailable")
local INPUT = json.deserialize(response.body) :: any

local reasons = {}
local verdict = "ALLOW"

local function block(reason)
	verdict = "BLOCK"
	table.insert(reasons, reason)
end

local function note(reason)
	table.insert(reasons, reason)
end

-- ------------------------------------------------------- shape extraction --

local function shapeOf(value)
	local t = typeof(value)
	if t == "table" then
		local shape = { kind = "table", keys = {} }
		for k, v in value do
			shape.keys[tostring(k)] = shapeOf(v)
		end
		return shape
	end
	return { kind = t }
end

local function diffShapes(base, proposed, path, drops)
	if base.kind ~= proposed.kind then
		note(path .. " retyped " .. base.kind .. " -> " .. proposed.kind .. " - check stored-value compatibility")
		return
	end
	if base.kind ~= "table" then
		return
	end
	for k, bshape in base.keys do
		local pshape = proposed.keys[k]
		if pshape == nil then
			table.insert(drops, path .. "." .. k)
		else
			diffShapes(bshape, pshape, path .. "." .. k, drops)
		end
	end
	-- adds are ALLOW: backfilled from the template, no existing value touched
end

-- --------------------------------------------- non-literal default (DATA4) --

local function checkLiterals(source)
	local parsed = syntax.parse(source)
	local violations = 0
	local function checkExpr(node)
		local tag = node.tag
		if tag == "string" or tag == "number" or tag == "boolean" or tag == "nil" then
			return
		elseif tag == "unary" and node.operand.tag == "number" then
			return
		elseif tag == "table" then
			for _, entry in node.entries do
				checkExpr(entry.value)
			end
			return
		else
			block(string.format("%d|%d non-literal default - defaults must cross the static serialization boundary [GATE1]", node.location.beginLine, node.location.beginColumn))
			violations += 1
		end
	end
	-- the template is `return { ... }` (or local T = {...}; return T) with no
	-- requires and no Roblox globals; every value expression must be literal.
	-- export type statements are skipped: generated from the shape, not diffed.
	local v = visitor.create()
	v.visitStatReturn = function(stat)
		for _, pair in stat.expressions do
			if pair.node.tag == "table" then
				checkExpr(pair.node)
			end
		end
		return true
	end
	v.visitStatLocalDeclaration = function(stat)
		for i, pair in stat.variables do
			local valuePair = stat.values[i]
			if valuePair and valuePair.node.tag == "table" then
				checkExpr(valuePair.node)
			end
		end
		return true
	end
	visitor.visitBlock(parsed.root, v)
	return violations
end

-- --------------------------------------------------- Pre-fix migration scan --

local function sourceWritesKey(source, keyName)
	local parsedOk, parsed = pcall(syntax.parse, source)
	if not parsedOk then
		return false
	end
	local found = false
	local v = visitor.create()
	v.visitExprCall = function(call)
		local f = call.func
		if f.tag == "indexname" and f.index.text == "AddSetup" then
			local args = {}
			for _, pair in call.arguments do
				table.insert(args, pair.node)
			end
			local phase = args[1]
			if phase ~= nil and phase.tag == "string" and phase.token.text == "Pre" then
				local cb = args[2]
				if cb ~= nil and cb.tag == "function" then
					local vv = visitor.create()
					vv.visitStatAssign = function(stat)
						for _, vpair in stat.variables do
							local t = vpair.node
							if t.tag == "indexname" and t.index.text == keyName then
								found = true
							end
						end
						return true
					end
					visitor.visitBlock(cb.body, vv)
				end
			end
		end
		return true
	end
	visitor.visitBlock(parsed.root, v)
	return found
end

local function migrationWritesKey(keyName)
	for _, migration in INPUT.migrations or {} do
		if sourceWritesKey(migration.source, keyName) then
			return true
		end
	end
	return false
end

-- ------------------------------------------------------------------- main --

local proposedPath = INPUT.proposed_path or "proposed"

-- per-place fork is an instance-path test [R DATA5]: one template serves every place
if proposedPath:find("/PlaceServices/", 1, true) or proposedPath:find("^PlaceServices/") then
	block("per-place template fork - one template serves every place [DATA5]")
end

local function loadText(source, name)
	return luau.load(luau.compile(source), name)()
end

checkLiterals(INPUT.proposed)

local okBase, base = pcall(loadText, INPUT.baseline, "baseline")
local okProp, proposed = pcall(loadText, INPUT.proposed, "proposed")
if not okBase or typeof(base) ~= "table" then
	block("baseline module will not load: " .. tostring(base):gsub("\n", " "):sub(1, 100))
elseif not okProp or typeof(proposed) ~= "table" then
	block("proposed module will not load: " .. tostring(proposed):gsub("\n", " "):sub(1, 100))
else
	local drops = {}
	diffShapes(shapeOf(base), shapeOf(proposed), "", drops)
	for _, dropped in drops do
		local keyName = dropped:match("([^.]+)$")
		if migrationWritesKey(keyName) then
			table.insert(reasons, dropped .. " dropped with Pre-fix migration - stored value survives")
		else
			note(dropped .. " dropped with no Pre-fix migration writing the paired new key")
		end
	end
end

print(verdict)
for _, r in reasons do
	print(r)
end
process.exit(verdict == "ALLOW" and 0 or 2)
