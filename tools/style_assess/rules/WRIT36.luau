-- Section comments and the declaration boundaries they mark.
local lib = require("../stylelib")
local name = "WRIT36"
local headings = {
	["functions"] = true, ["private"] = true, ["public"] = true, ["services"] = true,
	["requires"] = true, ["types"] = true, ["constants"] = true, ["dependencies"] = true,
	["helpers"] = true, ["state"] = true, ["configuration"] = true, ["setup"] = true,
	["initialization"] = true, ["cleanup"] = true, ["public api"] = true, ["private methods"] = true,
	["event handlers"] = true, ["events"] = true,
}

local function sectionComment(text)
	local label = text:match("^%-%-%s*(.-)%s*$")
	if not label or label:match("^!") or label:match("^%-%-%.") then
		return false
	end
	local word = label:lower():match("^(.-):?$")
	return headings[word]
		or label:match("^[-=]+%s*[%w ].*[-=]+$") ~= nil
		or label:match("^[%a][%w /_-]*:$") ~= nil
		or label:match("^[A-Z][A-Z0-9 _/-]+$") ~= nil
end

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local module = lib.module(ast, bindings)
	local dividers = lib.dividers(ast, source)
	dividers.events = nil
	local seen, out = {}, {}
	local allowed = { ["-- privates"] = true, ["-- publics"] = true }
	local function report(location, subject, remedy)
		table.insert(out, lib.violation(name, location, subject, remedy, sourcepath))
	end

	for _, comment in source.comments do
		local text = comment.text:gsub("[ \t\r]+$", "")
		if lib.topLevelComment(ast, source, comment) then
			if allowed[text] then
				if seen[text] then
					report(comment.location, "repeated " .. text, "keep one divider per section")
				end
				seen[text] = true
			elseif sectionComment(text) then
				report(comment.location, "unsupported section comment", "use only -- privates and -- publics")
			end
		end
	end
	local function check(location, key)
		local section = if key and (lib.pascal(key) or key == "new") then "publics" else "privates"
		if lib.sectionOf(location.beginLine, dividers) ~= section then
			report(location, (if dividers[section] then "declaration under the wrong divider" else "missing -- " .. section),
				"put this declaration under -- " .. section)
		end
	end
	for _, stat in ast.statements do
		if stat.tag == "localfunction" then
			check(stat.location, nil)
		elseif stat.tag == "function" then
			local head = stat.name
			if module and lib.binding(head.expression) == module then
				check(stat.location, lib.member(head))
			end
		elseif stat.tag == "local" or stat.tag == "assign" then
			for i, pair in stat.variables do
				local value = lib.unwrap(lib.value(stat, i))
				local member = module and lib.binding(pair.node.expression) == module
				if value and value.tag == "function" and (stat.tag == "local" or member) then
					check(stat.location, member and lib.member(pair.node) or nil)
				end
			end
		end
	end
	if dividers.privates and dividers.publics and dividers.privates > dividers.publics then
		report(lib.at(dividers.publics, 1), "section order", "put -- privates before -- publics")
	end
	return out
end

return { name = name, lint = lint }
