//! Runs a hot reload fixture in Lute: the bridge modules, engine doubles and the Luau the
//! harness generated, which arrives over loopback so none of it is written to disk.
use serde_json::{json, Value};
use std::{fs, path::Path, time::Duration};

const MODULES: [(&str, &str); 6] = [
    ("PatchCore", include_str!("../../tools/hot_reload/PatchCore.luau")),
    ("Calls", include_str!("../../tools/hot_reload/Calls.luau")),
    ("Drafts", include_str!("../../tools/hot_reload/Drafts.luau")),
    ("GuiTargets", include_str!("../../tools/hot_reload/GuiTargets.luau")),
    ("Watch", include_str!("../../tools/hot_reload/Watch.luau")),
    ("Runner", include_str!("../../tools/hot_reload/Bridge.server.luau")),
];
const HEAD: &str = r#"local json = require("@std/json")
local luau = require("@std/luau")
local net = require("@std/net")
local ARGS = { ... }
local response = net.request(ARGS[3] .. "/input")
assert(response.ok, "loopback input unavailable")
local input = json.deserialize(response.body) :: any
-- What each piece of Luau takes in place of the engine's globals.
local PARAMETERS = "game, Instance, typeof, task, Enum, script, require"
local bodies = {}
"#;
const TAIL: &str = r#"
local Harness = { Core = bodies.PatchCore(nil, nil, typeof), bodies = bodies, commands = {} }
local function call(body, engine, script, require)
	return body(engine.game, engine.Instance, engine.typeof, engine.task, engine.Enum, script, require)
end
function Harness.Compile(source, name)
	const code = luau.compile(`return function({PARAMETERS}) {source}\nend`)
	return luau.load(code, name, setmetatable({}, { __index = _G }))()
end
-- Loads a bridge module or runs the bridge script, as `require` or the engine would.
function Harness.Load(module, engine, require)
	return call(assert(bodies[module.Name], "unexpected bridge module"), engine, module, require)
end
-- Runs a module's own source.
function Harness.Run(module, engine, require)
	return call(Harness.Compile(module.Source, module.Name), engine, module, require)
end
-- Runs a generated command as the connector would.
function Harness.Command(name, engine, require)
	return call(assert(Harness.commands[name], name), engine, nil, require)
end
for name, code in input.commands do
	if type(name) == "string" then
		Harness.commands[name] = Harness.Compile(code, name)
	end
end
"#;

/// Runs `fixture`, which returns `function(Harness, input)`, and returns what it printed.
pub fn run(lute: &Path, fixture: &str, commands: &[(&str, String)], extra: Value) -> String {
    let mut driver = HEAD.to_string();
    for (name, source) in MODULES {
        driver.push_str(&format!(
            "bodies.{name} = function(game, Instance, typeof, task, Enum, script, require)\n{source}\nend\n"
        ));
    }
    driver.push_str(TAIL);
    driver.push_str(&format!(
        "Harness.Doubles = (function()\n{}\nend)()(json)\nlocal run = (function()\n{fixture}\nend)()\nrun(Harness, input)\n",
        include_str!("../fixtures/hot_reload_doubles.luau")
    ));
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("driver.luau");
    fs::write(&path, driver).unwrap();
    let mut input = json!({
        "commands": commands.iter().map(|(n, c)| (n.to_string(), json!(c)))
            .collect::<serde_json::Map<_, _>>(),
    });
    input
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().cloned().unwrap_or_default());
    let result =
        rblx_harness::studio_write::run_lute_loopback(lute, &path, &input, Duration::from_secs(60))
            .unwrap();
    let text = format!("{}{}", result.stdout, result.stderr);
    assert!(result.success, "{text}");
    text
}
