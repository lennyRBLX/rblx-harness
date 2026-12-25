-- Runs rule families over Studio sources that the harness serves on loopback, and posts the
-- findings back. Script text stays in memory: nothing here writes a file.
-- Usage: lute run rule_host.luau <tools-directory> http://127.0.0.1:<port>/<token>
local json = require("@std/json")
local luau = require("@std/luau")
local net = require("@lute/net")
local runner = require("./rule_runner")
local scope = require("./rule_scope")
local fingerprints = require("./style_assess/fingerprint")

local args = { ... }
local tools, base = args[2], args[3]
assert(tools and base and base:match("^http://127%.0%.0%.1:%d+/%x+$"), "usage: rule_host.luau <tools> <loopback-url>")

local response = net.client.request(base .. "/sources", { method = "GET" })
assert(response.ok, `source request failed: {response.status}`)
local request = json.deserialize(response.body)

local entries = {}
for i, entry in request.entries do
	local root, parseError = runner.parse(entry.text)
	entries[i] = {
		text = entry.text,
		label = entry.path,
		root = root,
		parseError = parseError,
		sourcepath = scope.entry(entry.path, entry.class, entry.run),
	}
end

local jobs = {}
for _, job in request.jobs do
	local config = luau.loadModule(job.config).lute.lint
	local rules = runner.load(tools, job.tool)
	local documents, errors = {}, {}
	for _, index in job.entries do
		local entry = entries[index]
		local items, failure
		if job.tool == "style_assess" then
			local ok, result = pcall(runner.style, rules, config, entry.root, entry.parseError, entry.text, entry.sourcepath)
			if ok then
				items = result
			else
				failure = `{entry.label}: {result}`
			end
		else
			items, failure = runner.lute(rules, config, entry.root, entry.parseError, entry.label, entry.sourcepath)
		end
		if items then
			table.insert(documents, { entry = index, items = items })
		else
			table.insert(errors, failure)
		end
	end
	table.insert(jobs, { tool = job.tool, documents = documents, errors = errors })
end

-- A script that does not parse has no functions to compare. Its own style job reports it.
local reuse = { rows = {}, errors = {}, unparsed = {} }
for _, index in request.reuse or {} do
	local entry = entries[index]
	if entry.root == nil then
		table.insert(reuse.unparsed, entry.label)
	else
		for _, row in fingerprints.rows(entry.text, entry.root) do
			table.insert(reuse.rows, { index, row[1], row[2], row[3] })
		end
	end
end

local posted = net.client.request(base .. "/findings", {
	method = "POST",
	body = json.serialize({ jobs = jobs, reuse = reuse }),
	headers = { ["Content-Type"] = "application/json" },
})
assert(posted.ok, `findings post failed: {posted.status}`)
print("rule_host|posted")
