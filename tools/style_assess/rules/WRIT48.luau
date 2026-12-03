-- Lexical unused bindings and dead stores within straight-line code.
local lib = require("../stylelib")
local name = "WRIT48"

local function lint(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local out, assigned, terminal = {}, {}, { [ast] = true }
	local function report(location, subject, remedy)
		table.insert(out, lib.violation(name, location, subject, remedy, sourcepath))
	end
	for decl, entry in bindings do
		if not decl.name.text:match("^_") and #entry.reads == 0 and #entry.typeReads == 0 then
			local parameter = not entry.stat and #entry.writes == 0
			report(decl.location, (if #entry.writes > 0 then "write-only local " elseif parameter then "unused binding " else "unused local ")
				.. decl.name.text, "remove the binding or use an underscore for an intentionally unused argument")
		end
		if #entry.reads > 0 and #entry.writes > 0 and not decl.name.text:match("^_") then
			for _, stat in entry.writes do
				assigned[stat] = assigned[stat] or {}
				assigned[stat][decl] = true
			end
			if entry.stat and entry.value and entry.stat.tag == "local" then
				assigned[entry.stat] = assigned[entry.stat] or {}
				assigned[entry.stat][decl] = true
			end
		end
	end
	lib.walk(ast, {
		visitExprFunction = function(fn)
			terminal[fn.body] = true
		end,
		visitStatBlock = function(block)
			local pending = {}
			for _, stat in block.statements do
				-- A closure may observe an earlier value when invoked from any
				-- call site. Blocks and loops can also skip or repeat stores.
				if stat.tag ~= "assign" and stat.tag ~= "compoundassign" and stat.tag ~= "local"
					and stat.tag ~= "expression" and stat.tag ~= "return" then
					table.clear(pending)
				end
				for decl, write in pending do
					for _, read in bindings[decl].reads do
						if read.upvalue or not lib.before(read.location, stat.location)
							and read.location.beginLine <= stat.location.endLine then
							pending[decl] = nil
							break
						end
					end
				end
				for decl in assigned[stat] or {} do
					local write = pending[decl]
					if write then
						report(write.location, "unused assignment to " .. decl.name.text, "remove the overwritten assignment")
					end
					pending[decl] = stat
				end
			end
			if terminal[block] then
				for decl, write in pending do
					local captured = false
					for _, read in bindings[decl].reads do
						captured = captured or read.upvalue
					end
					if not captured then
						report(write.location, "unused assignment to " .. decl.name.text, "remove the unread assignment")
					end
				end
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
