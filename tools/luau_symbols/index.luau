local fs = require("@std/fs")
local json = require("@std/json")
local syntax = require("@std/syntax")
local visitor = require("@std/syntax/visitor")

local args = { ... }
local request = json.deserialize(fs.readFileToString(args[2]))
local query = request.query
local LIMIT = 20
local matches, skipped = {}, {}
local total, afterCursor, skippedCount, scanned = 0, 0, 0, 0

local function prefix(text, limit)
	if #text <= limit then return text end
	return text:sub(1, utf8.offset(text, 0, limit + 1) - 1)
end

local function skip(path, reason)
	if request.scoped then error(path .. ": " .. reason, 0) end
	skippedCount += 1
	if #skipped < LIMIT then table.insert(skipped, { path = path, reason = prefix(reason, 256) }) end
end

local stop = { a=true, an=true, the=true, ["and"]=true, to=true, of=true, ["in"]=true, on=true,
	["for"]=true, from=true, into=true, by=true, that=true, this=true, with=true, it=true,
	["function"]=true, method=true, find=true, which=true, what=true, is=true, does=true }

local function words(text)
	local result = {}
	text = text:gsub("(%u)(%u%l)", "%1 %2"):gsub("(%l)(%u)", "%1 %2"):lower()
	for word in text:gmatch("[%w]+") do
		if not stop[word] then
			if #word > 4 and word:sub(-1) == "s" and word:sub(-2) ~= "ss" then word = word:sub(1, -2) end
			result[word] = true
		end
	end
	return result
end

local terms = query.description and words(query.description)
if terms and not next(terms) then error("description needs at least one searchable term", 0) end

local function score(name, doc, body)
	if query.name then
		local needle = query.name:lower():gsub(":", ".")
		local full = name:lower():gsub(":", ".")
		if full == needle then return 4 end
		if full:match("([^.]+)$") == needle then return 3 end
		if query.kind == "function" and full:find(needle, 1, true) then return 1 end
		return 0
	end
	if not terms then return 1 end
	local names, comments, code = words(name), words(doc), words(prefix(body, 4096))
	local sum = 0
	for term in terms do
		sum += if names[term] then 8 elseif comments[term] then 4 elseif code[term] then 1 else 0
	end
	return sum
end

local function before(a, b)
	if a.score ~= b.score then return a.score > b.score end
	if a.path ~= b.path then return a.path < b.path end
	if a.first ~= b.first then return a.first < b.first end
	return a.first_column < b.first_column
end

local function keep(row)
	total += 1
	if query.cursor and not before(query.cursor, row) then return end
	afterCursor += 1
	table.insert(matches, row)
	if #matches > LIMIT then
		table.sort(matches, before)
		table.remove(matches)
	end
end

local function docComment(token)
	local trivia = token and token.leadingTrivia or {}
	local items = {}
	for i = #trivia, 1, -1 do
		local t = trivia[i]
		if t.tag == "whitespace" then
			if t.location.endLine - t.location.beginLine > 1 then break end
		elseif t.tag == "comment" or t.tag == "blockcomment" then
			table.insert(items, 1, t.text)
		else
			break
		end
	end
	return table.concat(items, "\n")
end

local function exprName(node)
	if not node then return nil end
	if node.tag == "local" then return node["local"].name.text, node.token end
	if node.tag == "global" then return node.name.text, node.name end
	if node.tag == "indexname" or node.tag == "index" then
		local base, token = exprName(node.expression)
		if not base then return nil end
		if node.tag == "indexname" then return base .. node.accessor.text .. node.index.text, token end
		if node.index.tag == "string" then return base .. "." .. node.index.token.text, token end
	end
	return nil
end

local function scan(file)
	local source = fs.readFileToString(file.file)
	if not utf8.len(source) then error("source is not UTF-8", 0) end
	local tree = syntax.parse(source)
	local offsets = tree.lineOffsets
	local function beginAt(loc) return offsets[loc.beginLine] + loc.beginColumn - 1 end
	local function endAt(loc) return offsets[loc.endLine] + loc.endColumn - 1 end
	local names, lineHits = {}, {}
	local function record(name, loc, last, token, kind, exported)
		if query.line and (query.line < loc.beginLine or query.line > last.endLine) then return end
		local firstByte, endByte = beginAt(loc), endAt(last)
		local snippet = source:sub(firstByte, endByte - 1)
		local doc = docComment(token)
		local rank = score(name, doc, snippet)
		if rank == 0 then return end
		local text = prefix(snippet, 2400)
		local row = { name = name, path = file.path, kind = kind, first = loc.beginLine, last = last.endLine,
			first_column = loc.beginColumn, end_column = last.endColumn, score = rank,
			text = text, text_complete = #text == #snippet, exported = exported,
			doc = if doc ~= "" then prefix(doc, 320) else nil }
		if query.line then
			-- Distinct siblings can share a line; remove only an enclosing function.
			for i = #lineHits, 1, -1 do
				local hit = lineHits[i]
				if firstByte >= hit.firstByte and endByte <= hit.endByte then
					table.remove(lineHits, i)
				elseif hit.firstByte >= firstByte and hit.endByte <= endByte then
					return
				end
			end
			table.insert(lineHits, { firstByte = firstByte, endByte = endByte, row = row })
		else
			keep(row)
		end
	end
	local v = visitor.create()
	if query.kind == "type" then
		local function visitType(n)
			record(n.name.text, n.location, n.location, n.export or n.typeToken or n.type,
				if n.tag == "typefunction" then "type_function" else "type_alias", n.export ~= nil)
			return true
		end
		v.visitStatTypeAlias = visitType
		v.visitStatTypeFunction = visitType
	else
		v.visitStatTypeFunction = function() return false end
		local namedTables = {}
		local function bind(node, name, loc, token)
			if node.tag == "function" then
				local key = endAt(node.location)
				if not names[key] then names[key] = { name = name, loc = loc, token = token } end
			elseif node.tag == "table" and not namedTables[beginAt(node.location)] then
				namedTables[beginAt(node.location)] = true
				for _, entry in node.entries do
					local field
					if entry.kind == "record" then field = entry.key.text
					elseif entry.kind == "general" and entry.key.tag == "string" then field = entry.key.token.text end
					if field then
						local token = entry.indexerOpen or entry.key
						bind(entry.value, if name then name .. "." .. field else field, entry.location, token)
					end
				end
			end
		end
		v.visitStatFunction = function(n)
			bind(n.func, exprName(n.name), n.location, n.func.functionKeyword)
			return true
		end
		v.visitStatLocalFunction = function(n)
			bind(n.func, n.name.name.text, n.location, n.localKeyword)
			return true
		end
		v.visitStatLocalDeclaration = function(n)
			for i, pair in n.variables do
				local value = n.values[i]
				if value then
					bind(value.node, pair.node.name.text, if #n.variables == 1 then n.location else value.node.location, n.localKeyword)
				end
			end
			return true
		end
		v.visitStatAssign = function(n)
			for i, pair in n.variables do
				local value = n.values[i]
				local name, token = exprName(pair.node)
				if name and value then
					bind(value.node, name, if #n.variables == 1 then n.location else value.node.location, token)
				end
			end
			return true
		end
		v.visitExprTable = function(n)
			bind(n, nil, n.location, n.openBrace)
			return true
		end
		v.visitExprFunction = function(n)
			local item = names[endAt(n.location)]
			record(if item then item.name else "<anonymous>", if item then item.loc else n.location,
				n.location, if item then item.token else n.functionKeyword, "function")
			return true
		end
	end
	visitor.visitBlock(tree.root, v)
	for _, hit in lineHits do keep(hit.row) end
end

for _, path in request.oversized do skip(path, "file exceeds 8 MiB") end
for _, file in request.files do
	local ok, reason = pcall(scan, file)
	if ok then scanned += 1 else skip(file.path, tostring(reason)) end
end
table.sort(matches, before)
local more = afterCursor > #matches
local nextCursor
if more then
	local last = matches[#matches]
	nextCursor = { score = last.score, path = last.path, first = last.first, first_column = last.first_column }
end
print(json.serialize({ matches = matches, total = total, scanned = scanned, skipped = skipped,
	skipped_count = skippedCount, truncated = more, next_cursor = nextCursor }))
