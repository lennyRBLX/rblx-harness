-- shared helpers for the style_assess lint rules
local visitor = require("@std/syntax/visitor")
local syntax = require("@std/syntax")
local scope = require("../rule_scope")

local lib = {}

-- Path scoping matches instance paths, ClassName and RunContext (see ../rule_scope).
lib.scope = scope
lib.specSubject = scope.specSubject
lib.inPaths = scope.inPaths

local styleReferences = {
	WRIT10 = "names",
	WRIT12 = "blank-lines",
	WRIT14 = "multiline-tables",
	WRIT15 = "token-spacing",
	WRIT19 = "file-order",
	WRIT20 = "function-use-and-calls",
	WRIT25 = "services-and-requires",
	WRIT34 = "file-order",
	WRIT35 = "services-and-requires",
	WRIT36 = "section-comments",
	WRIT37 = "indent-and-line-limits",
	WRIT38 = "indent-and-line-limits",
	WRIT40 = "statements-and-calls",
	WRIT43 = "table-shapes-and-keys",
	WRIT44 = "table-shapes-and-keys",
	WRIT46 = "names",
	WRIT47 = "failures-and-assertions",
	WRIT48 = "unused-code",
	WRIT49 = "bindings-and-builtins",
	WRIT51 = "table-shapes-and-keys",
	WRIT52 = "early-guards",
	WRIT53 = "owned-state",
	WRIT54 = "early-guards",
	WRIT55 = "function-use-and-calls",
	WRIT56 = "types-and-untrusted-input",
	WRIT57 = "comments",
	WRIT58 = "bindings-and-builtins",
	WRIT59 = "types-and-untrusted-input",
}

local practiceReferences = {
	WRIT60 = "build-a-test",
	WRIT61 = "jest-in-luau",
	WRIT62 = "build-a-test",
	WRIT63 = "build-a-test",
}

function lib.violation(name, location, subject, remedy, sourcepath, styleReference)
	local anchor = styleReference or styleReferences[name]
	local practice = practiceReferences[name]
	if anchor then
		remedy ..= " (style.md#" .. anchor .. ")"
	elseif practice then
		remedy ..= " (practice.md#" .. practice .. ")"
	end
	return {
		lintname = name,
		location = location,
		message = subject .. "|" .. remedy,
		severity = "warning",
		sourcepath = sourcepath,
	}
end

function lib.at(line, col)
	return syntax.span.create({ beginLine = line, beginColumn = col, endLine = line, endColumn = col })
end

function lib.stringValue(node)
	-- token.text on a string constant is the content, quotes excluded
	if node == nil or node.tag ~= "string" then
		return nil
	end
	return node.token.text
end

local DIVIDERS = { privates = true, publics = true, events = true }

function lib.dividers(ast, source)
	local found = {}
	for _, comment in source.comments do
		local name = comment.text:match("^%-%- (%a+)[ \t\r]*$")
		if DIVIDERS[name] and lib.topLevelComment(ast, source, comment) then
			found[name] = found[name] or comment.location.beginLine
		end
	end
	return found
end

-- which section a line falls in, given the divider lines
function lib.sectionOf(line, divs)
	local best, bestLine = nil, -1
	for name, dline in divs do
		if dline <= line and dline > bestLine then
			best, bestLine = name, dline
		end
	end
	return best
end

-- iterate a Punctuated list's nodes
function lib.nodes(punctuated)
	local out = {}
	for _, pair in punctuated or {} do
		table.insert(out, pair.node)
	end
	return out
end

-- the method name of a `recv:Method(...)` call, or nil
function lib.methodCall(callNode)
	if callNode.tag ~= "call" then
		return nil
	end
	local f = callNode.func
	if f.tag == "indexname" and f.accessor.text == ":" then
		return f.index.text, f
	end
	return nil
end

-- global function call name (`pcall(...)` -> "pcall"), or nil
function lib.globalCall(callNode)
	if callNode.tag ~= "call" then
		return nil
	end
	local f = callNode.func
	if f.tag == "global" then
		return f.name.text
	end
	return nil
end

-- render a dotted head for subject strings: workspace.A.B -> "workspace.A.B"
function lib.chainText(node)
	if node == nil then
		return nil
	elseif node.tag == "global" then
		return node.name.text
	elseif node.tag == "local" then
		return node.token.text
	elseif node.tag == "indexname" then
		local head = lib.chainText(node.expression)
		if head == nil then
			return nil
		end
		return head .. node.accessor.text .. node.index.text
	end
	return nil
end

function lib.walk(ast, callbacks)
	local v = visitor.create()
	for key, callback in callbacks do
		v[key] = function(node)
			return callback(node) ~= false
		end
	end
	visitor.visitBlock(ast, v)
end

function lib.unwrap(node)
	while node and (node.tag == "group" or node.tag == "cast") do
		node = node.expression or node.operand
	end
	return node
end

function lib.global(node, name)
	return node and node.tag == "global" and node.name.text == name
end

function lib.member(node)
	if node and node.tag == "indexname" then
		return node.index.text
	elseif node and node.tag == "index" then
		return lib.stringValue(node.index)
	end
	return nil
end

function lib.binding(node)
	return node and node.tag == "local" and node["local"] or nil
end

function lib.before(a, b)
	return a.beginLine < b.beginLine or a.beginLine == b.beginLine and a.beginColumn < b.beginColumn
end

local function indexSyntax(value, seen, source)
	if typeof(value) ~= "table" or seen[value] then
		return
	end
	seen[value] = true
	if value.kind == "expr" and value.tag == "string" then
		-- The token span for a long string is sometimes reported on one
		-- line. The expression span covers the actual delimiters and bytes.
		table.insert(source.literals, value.location)
		table.insert(source.tokens, {
			kind = "token",
			text = lib.raw(source, value.location),
			location = value.location,
		})
		indexSyntax(value.token.leadingTrivia, seen, source)
		indexSyntax(value.token.trailingTrivia, seen, source)
		return
	end
	if value.kind == "expr" and value.tag == "interpolatedstring" then
		table.insert(source.literals, value.location)
	end
	if value.kind == "token" or value.tag == "eof" then
		if value.text ~= "" then
			table.insert(source.tokens, value)
		end
		indexSyntax(value.leadingTrivia, seen, source)
		indexSyntax(value.trailingTrivia, seen, source)
	elseif value.tag == "comment" or value.tag == "blockcomment" then
		table.insert(source.comments, value)
	else
		for key, child in value do
			-- Local references point back to the declaration, often through a type.
			if key ~= "local" then
				indexSyntax(child, seen, source)
			end
		end
	end
end

function lib.source(text, ast, eof)
	local source = {
		text = text,
		newline = text:match("\r?\n") or "\n",
		lines = string.split(text, "\n"),
		offsets = { 1 },
		tokens = {},
		comments = {},
		literals = {},
		protected = {},
		verbatim = {},
	}
	for i, line in source.lines do
		source.offsets[i + 1] = source.offsets[i] + #line + 1
	end
	local seen = {}
	indexSyntax(ast, seen, source)
	indexSyntax(eof, seen, source)
	local function sort(items)
		table.sort(items, function(a, b)
			return lib.before(a.location, b.location)
		end)
	end
	sort(source.tokens)
	sort(source.comments)
	table.sort(source.literals, lib.before)
	local function protect(loc)
		for i = loc.beginLine, loc.endLine - 1 do
			source.verbatim[i] = true
			source.protected[i + 1] = true
		end
	end
	for _, loc in source.literals do
		protect(loc)
	end
	for _, comment in source.comments do
		protect(comment.location)
	end
	return source
end

local sources = setmetatable({}, { __mode = "k" })

function lib.remember(ast, source)
	sources[ast] = source
end

function lib.read(ast, sourcepath)
	local source = sources[ast]
	-- The rule host remembers every source it parses, EOF trivia included.
	assert(source, "source text was not remembered")
	return source
end

function lib.offset(source, line, column)
	return source.offsets[line] + column - 1
end

function lib.range(source, location)
	return lib.offset(source, location.beginLine, location.beginColumn),
		lib.offset(source, location.endLine, location.endColumn)
end

function lib.raw(source, location)
	local first, last = lib.range(source, location)
	return source.text:sub(first, last - 1)
end

function lib.topLevelComment(ast, source, comment)
	local loc = comment.location
	if not source.lines[loc.beginLine]:sub(1, loc.beginColumn - 1):match("^[ \t]*$") then
		return false
	end
	for _, stat in ast.statements do
		local span = stat.location
		if span.beginLine <= loc.beginLine and loc.beginLine <= span.endLine then
			return false
		end
	end
	return true
end

function lib.columns(text)
	local _, tabs = text:gsub("\t", "")
	return (utf8.len(text) or #text) + 3 * tabs
end

function lib.guard(stat)
	if stat.tag ~= "conditional" or stat.elseBlock then
		return false
	end
	local function exits(block)
		local body = block.statements
		local first = body[1]
		return #body == 1 and (first.tag == "return" or first.tag == "continue" or first.tag == "break"
			or first.tag == "expression" and lib.globalCall(first.expression) == "error")
	end
	if not exits(stat.thenBlock) then
		return false
	end
	for _, branch in stat.elseifs do
		if not exits(branch.thenBlock) then
			return false
		end
	end
	return true
end

function lib.value(stat, i)
	local pair = stat.values and stat.values[i or 1]
	return pair and pair.node
end

function lib.scalar(node)
	node = lib.unwrap(node)
	return node and (node.tag == "number" or node.tag == "string" or node.tag == "boolean"
		or node.tag == "unary" and node.operator.text == "-" and node.operand.tag == "number")
end

function lib.constantName(name)
	return name:match("^[A-Z][A-Z0-9_]*$") ~= nil and not name:find("__", 1, true)
		and not name:match("_$")
end

function lib.camel(name)
	return name:match("^%l[%w]*$") ~= nil
end

function lib.pascal(name)
	return name:match("^%u[%w]*$") ~= nil
end

local bindingCache = setmetatable({}, { __mode = "k" })

function lib.bindings(ast)
	if bindingCache[ast] then
		return bindingCache[ast]
	end
	local result, writes, scopes = {}, {}, {}
	local namespaces = {}
	local function namespace(decl)
		local name = decl.name.text
		namespaces[name] = namespaces[name] or {}
		table.insert(namespaces[name], { decl = decl, scope = scopes[#scopes] })
	end
	local function info(decl)
		if not result[decl] then
			result[decl] = { reads = {}, writes = {}, typeReads = {}, decl = decl }
		end
		return result[decl]
	end
	local function assign(node, stat, compound)
		local binding = lib.binding(node)
		if binding and binding.name then
			table.insert(info(binding).writes, stat)
			writes[node] = not compound
		end
	end
	lib.walk(ast, {
		visitStatBlock = function(block)
			table.insert(scopes, block)
		end,
		visitStatBlockEnd = function()
			table.remove(scopes)
		end,
		visitLocal = function(decl)
			if decl.name then
				info(decl)
			end
		end,
		visitStatLocalDeclaration = function(stat)
			for i, pair in stat.variables do
				local entry = info(pair.node)
				entry.value, entry.stat = lib.value(stat, i), stat
				namespace(pair.node)
			end
		end,
		visitTypeReference = function(annotation)
			if not annotation.prefix then
				return
			end
			local candidates = namespaces[annotation.prefix.text] or {}
			for i = #candidates, 1, -1 do
				local candidate = candidates[i]
				local entry = info(candidate.decl)
				if lib.before(entry.stat.location, annotation.location)
					and syntax.span.subsumes(candidate.scope.location, annotation.location) then
					table.insert(entry.typeReads, annotation)
					break
				end
			end
		end,
		visitStatLocalFunction = function(stat)
			local entry = info(stat.name)
			entry.value, entry.stat = stat.func, stat
		end,
		visitStatAssign = function(stat)
			for _, pair in stat.variables do
				assign(pair.node, stat, false)
			end
		end,
		visitStatCompoundAssign = function(stat)
			assign(stat.variable, stat, true)
		end,
		visitStatFunction = function(stat)
			assign(stat.name, stat, false)
		end,
		visitExprLocal = function(node)
			if not writes[node] and node["local"].name then
				table.insert(info(node["local"]).reads, node)
			end
		end,
	})
	bindingCache[ast] = result
	return result
end

function lib.resolve(node, bindings)
	local seen = {}
	node = lib.unwrap(node)
	while lib.binding(node) do
		local entry = bindings[lib.binding(node)]
		if not entry or #entry.writes > 0 or seen[entry] then
			break
		end
		seen[entry] = true
		node = lib.unwrap(entry.value)
	end
	return node
end

function lib.returned(ast)
	local last = ast.statements[#ast.statements]
	if last and last.tag == "return" and #last.expressions == 1 then
		local value = lib.unwrap(last.expressions[1].node)
		if lib.chainText(value.func) == "table.freeze" and #value.arguments == 1 then
			return lib.unwrap(value.arguments[1].node)
		end
		return value
	end
	return nil
end

function lib.module(ast, bindings)
	local returned = lib.returned(ast)
	local value = lib.resolve(returned, bindings)
	if value and value.tag == "table" then
		return lib.binding(returned), value
	end
	return nil, nil
end

function lib.functions(ast, bindings)
	local functions, members = {}, {}
	local module, literal = lib.module(ast, bindings)
	local function add(value, token, member, named)
		local func = lib.resolve(value, bindings)
		if not func or func.tag ~= "function" then
			return
		end
		local entry = functions[func] or {}
		functions[func] = entry
		entry.token = token or entry.token
		entry.named = named or entry.named
		entry.public = entry.public or member and token and (lib.pascal(token.text) or token.text == "new")
		entry.owner = entry.owner or member
		if member and token then
			members[token.text] = func
		end
	end
	local function isMember(node)
		return module and lib.binding(node.expression) == module
	end
	lib.walk(ast, {
		visitStatLocalFunction = function(stat)
			add(stat.func, stat.name.name, false, stat.name)
		end,
		visitStatLocalDeclaration = function(stat)
			for i, pair in stat.variables do
				local value = lib.unwrap(lib.value(stat, i))
				if value and value.tag == "function" then
					add(value, pair.node.name, false, pair.node)
				end
			end
		end,
		visitStatFunction = function(stat)
			local head = stat.name
			add(stat.func, head.index or head.name or head.token, isMember(head))
		end,
		visitStatAssign = function(stat)
			for i, pair in stat.variables do
				local head = pair.node
				if isMember(head) then
					local token = if head.tag == "indexname" then head.index else head.index and head.index.token
					add(lib.value(stat, i), token, true)
				end
			end
		end,
	})
	if literal then
		for _, entry in literal.entries do
			if entry.kind == "record" then
				add(entry.value, entry.key, true)
			end
		end
	else
		local returned = lib.returned(ast)
		local func = lib.resolve(returned, bindings)
		if func and func.tag == "function" then
			functions[func] = functions[func] or {}
			functions[func].public = true
		end
	end
	return functions, members
end

function lib.getService(node)
	local method, head = lib.methodCall(node or {})
	return method == "GetService" and lib.global(head.expression, "game")
end

function lib.constant(entry)
	if not entry.value or #entry.writes > 0 then
		return false
	end
	local name = entry.decl.name.text
	return lib.scalar(entry.value) or lib.constantName(name) and (entry.value.tag ~= "nil")
end

local function headerGroup(stat, bindings)
	if stat.tag == "typealias" or stat.tag == "typefunction" then
		return 6
	end
	if stat.tag ~= "local" then
		return nil
	end
	local group
	for i, pair in stat.variables do
		local name = pair.node.name.text
		local value = lib.unwrap(lib.value(stat, i))
		local kind
		if name == "m" and value and value.tag == "table" then
			kind = 7
		elseif lib.getService(value) then
			kind = 2
		elseif lib.globalCall(value or {}) == "require" then
			local binding = bindings[pair.node]
			kind = if #binding.typeReads > 0 and #binding.reads == 0 or name == "Types" or name:match("Types$") then 4 else 3
		elseif value and value.tag == "nil" then
			kind = 5
		elseif lib.constant(bindings[pair.node]) then
			kind = 1
		end
		if not kind or group and group ~= kind then
			return nil
		end
		group = kind
	end
	return group
end

local function readsWithin(entry, location)
	for _, list in { entry.reads, entry.typeReads } do
		for _, node in list do
			if syntax.span.subsumes(location, node.location) then
				return true
			end
		end
	end
	return false
end

-- Returns each statement's own group, the header statements, and each header
-- statement's placement: the group it sorts in and whether it reads an earlier
-- header binding. A dependent statement sorts in the group of the latest
-- binding it reads, or its own group when that is later.
function lib.header(ast, bindings, source)
	local groups, inHeader, placement = {}, {}, {}
	local open = true
	local dividers = lib.dividers(ast, source)
	local boundary = math.min(dividers.privates or math.huge, dividers.publics or math.huge,
		dividers.events or math.huge)
	local earlier = {}
	for _, stat in ast.statements do
		local group = headerGroup(stat, bindings)
		groups[stat] = group
		local latest
		if open and stat.tag == "local" then
			for i = #earlier, 1, -1 do
				if readsWithin(earlier[i].entry, stat.location) then
					latest = earlier[i]
					break
				end
			end
		end
		local placed = group
		if latest and latest.group ~= 7 then
			placed = math.max(group or latest.group, latest.group)
		end
		if not placed or stat.location.beginLine >= boundary then
			open = false
		end
		if open then
			inHeader[stat] = true
			placement[stat] = { group = placed, dependent = latest ~= nil and latest.group ~= 7 }
			if stat.tag == "local" then
				for _, pair in stat.variables do
					table.insert(earlier, { entry = bindings[pair.node], group = placed })
				end
			end
		end
		if placed == 7 then
			open = false
		end
	end
	return groups, inHeader, placement
end

function lib.optional(annotation)
	if not annotation then
		return false
	elseif annotation.tag == "optional" then
		return true
	elseif annotation.tag == "group" then
		return lib.optional(annotation.type)
	elseif annotation.tag == "reference" then
		return annotation.name.text == "nil"
	elseif annotation.tag == "union" then
		for _, pair in annotation.types do
			if lib.optional(pair.node) then
				return true
			end
		end
	end
	return false
end

function lib.fieldKind(key, value)
	if key:match("^_") or lib.camel(key) then
		return 1
	end
	if value and value.tag == "call" then
		local head = lib.chainText(value.func)
		local class = lib.stringValue(value.arguments[1] and value.arguments[1].node)
		if head and (head:match("Signal%.new$") or head == "Instance.new"
			and (class == "BindableEvent" or class == "RemoteEvent" or class == "UnreliableRemoteEvent")) then
			return 3
		end
	end
	return 2
end

return lib
