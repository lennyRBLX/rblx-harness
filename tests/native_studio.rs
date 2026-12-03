use std::{fs, path::Path, process::Command};

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_harness"))
        .args(args)
        .output()
        .expect("start harness")
}

fn generate(args: &[&str], output: &Path) -> String {
    let result = run(args);
    assert!(
        result.status.success(),
        "harness failed: {}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    fs::read_to_string(output).expect("generated command")
}

// Decode the quoted Luau literal following a generated assignment. This checks
// actual encoded bytes independently of the implementation's encoder.
fn assigned_bytes(command: &str, prefix: &str) -> Vec<u8> {
    let rest = command
        .split_once(prefix)
        .expect("missing assignment")
        .1
        .as_bytes();
    assert_eq!(rest.first(), Some(&b'"'));
    let mut bytes = Vec::new();
    let mut i = 1;
    while rest[i] != b'"' {
        if rest[i] == b'\\' {
            assert!(rest[i + 1..i + 4].iter().all(u8::is_ascii_digit));
            let n = (rest[i + 1] - b'0') as u16 * 100
                + (rest[i + 2] - b'0') as u16 * 10
                + (rest[i + 3] - b'0') as u16;
            bytes.push(u8::try_from(n).unwrap());
            i += 4;
        } else {
            bytes.push(rest[i]);
            i += 1;
        }
    }
    bytes
}

fn before(command: &str, first: &str, second: &str) {
    let a = command
        .find(first)
        .unwrap_or_else(|| panic!("missing {first:?}"));
    let b = command
        .find(second)
        .unwrap_or_else(|| panic!("missing {second:?}"));
    assert!(a < b, "{first:?} must precede {second:?}");
}

#[test]
fn hot_reload_and_source_persistence_refuse_stale_state_and_preserve_callers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let old = root.join("original.luau");
    let new = root.join("changed.luau");
    let target = root.join("target.json");
    let output = root.join("command.luau");
    let old_bytes = b"return {Value = \"old\"}\r\n";
    let new_bytes = "return {Value = \"炎\"}\r\n".as_bytes();
    fs::write(&old, old_bytes).unwrap();
    fs::write(&new, new_bytes).unwrap();
    fs::write(&target, r#"["ReplicatedStorage", "Quoted\".炎"]"#).unwrap();
    let old_path = old.to_str().unwrap();
    let new_path = new.to_str().unwrap();
    let target_path = target.to_str().unwrap();
    let out_path = output.to_str().unwrap();

    let args = [
        "studio",
        "reload",
        "patch",
        "--side",
        "Server",
        "--session",
        "HR1",
        "--path-file",
        target_path,
        "--source",
        new_path,
        "--expected",
        old_path,
        "--revision",
        "0",
        "--audited",
        "--output",
        out_path,
    ];
    let patch = generate(&args, &output);
    assert_eq!(assigned_bytes(&patch, "local Expected = "), old_bytes);
    assert_eq!(assigned_bytes(&patch, "Candidate.Source = "), new_bytes);
    assert!(patch.contains("ExpectedRevision = 0"));
    before(
        &patch,
        "assert(State.Revision == Request.ExpectedRevision",
        "local Candidate = Target:Clone()",
    );
    before(
        &patch,
        "assert(Target.Source == Expected",
        "local Candidate = Target:Clone()",
    );
    before(
        &patch,
        "assert(Editor:GetEditorSource(Target) == Expected",
        "local Candidate = Target:Clone()",
    );
    before(
        &patch,
        "assert(State.Status ~= \"Pending\"",
        "local Candidate = Target:Clone()",
    );
    before(
        &patch,
        "Candidate.Source = ",
        "Root.Command:Invoke(Request)",
    );
    assert!(patch.contains("if not Success then\n    Candidate:Destroy()"));
    assert!(!patch.contains("Target.Source = "));
    assert!(patch.contains("Ambiguous path segment"));
    assert!(patch.contains("Quoted\\034.\\231\\130\\142"));

    let undo = generate(
        &[
            "studio",
            "reload",
            "undo",
            "--side",
            "Server",
            "--session",
            "HR1",
            "--path-file",
            target_path,
            "--revision",
            "1",
            "--output",
            out_path,
        ],
        &output,
    );
    assert!(undo.contains("ExpectedRevision = 1"));
    assert!(undo.contains("Root.Command:Invoke(Request)"));
    assert!(!undo.contains("Target.Source = "));
    let bootstrap = generate(
        &[
            "studio",
            "reload",
            "bootstrap",
            "--side",
            "Client",
            "--session",
            "HR1",
            "--output",
            out_path,
        ],
        &output,
    );
    assert!(bootstrap.contains("PlayerScripts"));
    assert!(bootstrap.contains("Instance.new(\"LocalScript\")"));
    let snapshot = generate(
        &[
            "studio",
            "source",
            "snapshot",
            "--side",
            "Edit",
            "--path-file",
            target_path,
            "--output",
            out_path,
        ],
        &output,
    );
    assert!(snapshot.contains("Stored = Target.Source, Editor = Editor:GetEditorSource(Target)"));
    assert!(!snapshot.contains("Target.Source = "));
    let persist = generate(
        &[
            "studio",
            "source",
            "persist",
            "--side",
            "Edit",
            "--path-file",
            target_path,
            "--source",
            new_path,
            "--expected",
            old_path,
            "--expected-editor",
            old_path,
            "--output",
            out_path,
        ],
        &output,
    );
    assert_eq!(assigned_bytes(&persist, "local Expected = "), old_bytes);
    assert_eq!(
        assigned_bytes(&persist, "local ExpectedEditor = "),
        old_bytes
    );
    assert_eq!(assigned_bytes(&persist, "local NewSource = "), new_bytes);
    before(
        &persist,
        "assert(not RunService:IsRunning()",
        "Editor:UpdateSourceAsync",
    );
    before(
        &persist,
        "assert(Target.Source == Expected",
        "Editor:UpdateSourceAsync",
    );
    before(
        &persist,
        "assert(Editor:GetEditorSource(Target) == ExpectedEditor",
        "Editor:UpdateSourceAsync",
    );
    before(
        &persist,
        "if Current ~= ExpectedEditor or Target.Source ~= Expected then",
        "return NewSource",
    );
    before(
        &persist,
        "assert(Editor:GetEditorSource(Target) == NewSource",
        "Target.Source = NewSource",
    );
    before(
        &persist,
        "assert(Target.Source == Expected or Target.Source == NewSource",
        "Target.Source = NewSource",
    );

    generate(&args, &output);
    let original = fs::read(&output).unwrap();
    for (flag, replacement) in [
        ("--session", Some("bad/ID")),
        ("--revision", Some("-1")),
        ("--side", Some("Edit")),
        ("--path-file", Some(old_path)),
        ("--output", Some(old_path)),
        ("--audited", None),
    ] {
        let mut invalid = args.to_vec();
        let index = invalid.iter().position(|arg| *arg == flag).unwrap();
        if let Some(value) = replacement {
            invalid[index + 1] = value;
        } else {
            invalid.remove(index);
        }
        let result = run(&invalid);
        assert!(!result.status.success(), "accepted invalid {flag}");
        assert_eq!(
            fs::read(&output).unwrap(),
            original,
            "invalid {flag} changed output"
        );
        assert_eq!(
            fs::read(&old).unwrap(),
            old_bytes,
            "invalid {flag} changed input"
        );
        assert_eq!(
            fs::read(&new).unwrap(),
            new_bytes,
            "invalid {flag} changed input"
        );
    }
    for invalid_path in ["[]", "[\"\"]", "[42]", "not-json"] {
        fs::write(&target, invalid_path).unwrap();
        assert!(
            !run(&args).status.success(),
            "accepted invalid path {invalid_path}"
        );
        assert_eq!(fs::read(&output).unwrap(), original);
    }
}

#[test]
fn studio_rpc_targets_each_call_without_global_activation() {
    use rblx_harness::studio::StudioRpc;
    use serde_json::{json, Value};
    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("mcp.py");
    let log = tmp.path().join("calls.jsonl");
    fs::write(&script, r#"import json, sys
scenario, log = sys.argv[1:]
reads = 0
for line in sys.stdin:
    req = json.loads(line)
    if 'id' not in req: continue
    result = {}
    if req['method'] == 'tools/call':
        p = req['params']; name = p['name']; a = p['arguments']
        with open(log, 'a') as f: f.write(json.dumps(p) + '\n')
        text = ''
        if name == 'list_roblox_studios':
            ids = ['other', 'target'] if scenario != 'ambiguous' else ['target', 'duplicate']
            text = json.dumps([{'id': i, 'name': i, 'mode': 'Edit'} for i in ids])
        elif name == 'execute_luau' and a.get('studio_id') in ['other', 'target', 'duplicate']:
            sid = a['studio_id']; code = a['code']
            if 'JSONEncode' in code:
                text = json.dumps({'place_id': 123, 'universe_id': 456, 'name': sid})
            elif code == 'return game.PlaceId':
                if sid == 'target': reads += 1
                text = str(999 if sid == 'other' or scenario == 'wrong' or (scenario == 'changed' and reads > 1) else 123)
            else: text = '<<RIGS 0\n\nRIGS>>'
        else:
            print(json.dumps({'id': req['id'], 'error': {'message': 'unsupported or untargeted tool: ' + name}}), flush=True)
            continue
        result = {'content': [{'type': 'text', 'text': text}]}
    print(json.dumps({'id': req['id'], 'result': result}), flush=True)
"#).unwrap();
    let command = |scenario: &str| {
        format!(
            "/usr/bin/python3 '{}' '{}' '{}'",
            script.display(),
            scenario,
            log.display()
        )
    };
    let mut rpc = StudioRpc::new(Some(&command("identity")), 2).unwrap();
    assert_eq!(rpc.list_studios().unwrap().len(), 2);
    assert_eq!(
        rpc.read_place_identity("target").unwrap(),
        json!({"place_id":123,"universe_id":456,"name":"target"})
    );
    drop(rpc);
    fs::write(tmp.path().join("AGENTS.md"), "<!-- BEGIN rblx-harness project guidance -->\n## places\n\nmain|123\n<!-- END rblx-harness project guidance -->\n").unwrap();
    for (scenario, expected) in [
        ("selected", None),
        ("ambiguous", Some("ambiguous-studio")),
        ("wrong", Some("wrong-place")),
        ("changed", Some("wrong-place")),
    ] {
        let output = run(&[
            "--root",
            tmp.path().to_str().unwrap(),
            "studio",
            "clean",
            "--mcp-cmd",
            &command(scenario),
        ]);
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(cause) = expected {
            assert_eq!(output.status.code(), Some(3), "{scenario}: {text}");
            assert!(text.contains(cause), "{scenario}: {text}");
        } else {
            assert!(
                output.status.success(),
                "{text}{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
    let calls: Vec<Value> = fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(calls.iter().all(|c| c["name"] != "set_active_studio"));
    assert!(calls
        .iter()
        .filter(|c| c["name"] != "list_roblox_studios")
        .all(|c| c["arguments"]["studio_id"].is_string()));
    let execution = calls
        .iter()
        .find(|c| {
            c["arguments"]["code"]
                .as_str()
                .is_some_and(|s| s.contains("<<RIGS"))
        })
        .expect("selected Studio executes scan");
    assert_eq!(execution["arguments"]["studio_id"], "target");
}

fn lute_or_unrun(what: &str) -> Option<std::path::PathBuf> {
    let lute = rblx_harness::gates::bundled_tool("lute");
    if lute.is_file() {
        Some(lute)
    } else {
        println!("UNRUN|{what} requires tools/bin/lute");
        None
    }
}

fn lute_run(lute: &Path, script: &Path) -> String {
    let result = Command::new(lute).arg("run").arg(script).output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(result.status.success(), "{text}");
    text
}

#[test]
fn hot_reload_singleton_patch_undo_and_refused_pairs() {
    let Some(lute) = lute_or_unrun("singleton hot reload fixture") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let old = "local m = { Count = 0 }\nfunction m:Price()\n\treturn 10\nend\nfunction m:Buy()\n\tself.Count += 1\n\treturn self:Price()\nend\nreturn m\n";
    let patched = old.replace("return 10", "return 25");
    let second = old.replace("return 10", "return 30");
    fs::write(root.join("expected.luau"), old).unwrap();
    fs::write(root.join("target.json"), r#"["ReplicatedStorage", "Shop"]"#).unwrap();
    let pairs = |name: &str, find: &str, replace: &str| {
        let path = root.join(format!("{name}.json"));
        fs::write(
            &path,
            serde_json::json!([{"find": find, "replace": replace}]).to_string(),
        )
        .unwrap();
        path
    };
    let out = root.join("command.luau");
    let base = |action: &str| {
        vec![
            "studio".to_string(),
            "reload".into(),
            action.into(),
            "--side".into(),
            "Server".into(),
            "--session".into(),
            "HRS".into(),
            "--output".into(),
            out.to_str().unwrap().into(),
        ]
    };
    let target = root.join("target.json");
    let expected = root.join("expected.luau");
    let with_target = |action: &str, extra: &[String]| {
        let mut args = base(action);
        args.extend(["--path-file".into(), target.to_str().unwrap().into()]);
        args.extend_from_slice(extra);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        generate(&args, &out)
    };
    let patch = |revision: &str, pairs: &Path| {
        with_target(
            "patch",
            &[
                "--mode".into(),
                "singleton".into(),
                "--pairs".into(),
                pairs.to_str().unwrap().into(),
                "--expected".into(),
                expected.to_str().unwrap().into(),
                "--revision".into(),
                revision.into(),
                "--audited".into(),
            ],
        )
    };
    let undo = |revision: &str| with_target("undo", &["--revision".into(), revision.into()]);
    let bootstrap = {
        let args = base("bootstrap");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        generate(&args, &out)
    };
    let poll = {
        let args = base("poll");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        generate(&args, &out)
    };
    let first = pairs("first", "return 10", "return 25");
    let commands = [
        ("bootstrap", bootstrap),
        ("poll", poll),
        ("status", with_target("status", &[])),
        ("patch", patch("0", &first)),
        ("undo", undo("1")),
        ("zero", patch("2", &pairs("zero", "return 99", "return 1"))),
        ("many", patch("2", &pairs("many", "self", "this"))),
        ("second", patch("2", &pairs("second", "return 10", "return 30"))),
        ("undo3", undo("3")),
    ];
    let generated = commands.iter().find(|(n, _)| *n == "patch").unwrap();
    assert!(generated.1.contains("PatchCore.ApplyPairs(BaseSource, Pairs)"));
    before(
        &generated.1,
        "PatchCore.ApplyPairs(BaseSource, Pairs)",
        "local Candidate = Target:Clone()",
    );
    // Singleton mode takes pairs, not a whole source file, and rejects malformed pairs.
    let invalid = pairs("invalid", "", "x");
    let mut args = base("patch");
    args.extend(
        [
            "--path-file",
            target.to_str().unwrap(),
            "--mode",
            "singleton",
            "--pairs",
            invalid.to_str().unwrap(),
            "--expected",
            expected.to_str().unwrap(),
            "--revision",
            "0",
            "--audited",
        ]
        .map(String::from),
    );
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    assert!(!run(&refs).status.success(), "empty find accepted");
    let mut with_source = args.clone();
    let pos = with_source.iter().position(|a| a == "--pairs").unwrap();
    with_source[pos + 1] = first.to_str().unwrap().into();
    with_source.extend(["--source".into(), expected.to_str().unwrap().into()]);
    let refs: Vec<&str> = with_source.iter().map(String::as_str).collect();
    assert!(!run(&refs).status.success(), "singleton with --source accepted");

    let core = include_str!("../tools/hot_reload/PatchCore.luau");
    let bridge = include_str!("../tools/hot_reload/Bridge.server.luau");
    let fixture = include_str!("fixtures/hot_reload_singleton.luau");
    let quote = |s: &str| serde_json::to_string(s).unwrap();
    let mut script = format!(
        "local Core = (function()\n{core}\nend)()\nlocal Bridge = function(game, script, require, typeof, task)\n{bridge}\nend\nlocal commands = {{}}\n"
    );
    for (name, code) in &commands {
        script.push_str(&format!(
            "commands[{}] = function(game, Instance)\n{code}\nend\n",
            quote(name)
        ));
    }
    script.push_str(&format!(
        "local run = (function()\n{fixture}\nend)()\nrun(Core, Bridge, commands, {}, {}, {})\n",
        quote(old),
        quote(&patched),
        quote(&second)
    ));
    let path = root.join("singleton.luau");
    fs::write(&path, script).unwrap();
    let text = lute_run(&lute, &path);
    for marker in [
        "HRS patch pass",
        "HRS undo pass",
        "HRS refused pair pass",
        "HRS pass",
    ] {
        assert!(text.contains(marker), "{marker}: {text}");
    }
}

#[test]
fn argon_status_digest_luau_reports_edit_source_mismatch() {
    let Some(lute) = lute_or_unrun("Argon digest fixture") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let packages = root.join("shared/src/ReplicatedStorage/Packages");
    fs::create_dir_all(packages.join("Folder")).unwrap();
    fs::write(
        root.join("Main.project.json"),
        r#"{"name":"Main","tree":{"$className":"DataModel","ReplicatedStorage":{"$path":"shared/src/ReplicatedStorage"}}}"#,
    )
    .unwrap();
    fs::write(packages.join("Same.luau"), "return 1\r\n").unwrap();
    fs::write(packages.join("Edited.luau"), "return 2\n").unwrap();
    fs::write(packages.join("Folder/init.luau"), "return 3\n").unwrap();
    fs::write(packages.join("Absent.server.luau"), "print(4)\n").unwrap();
    let out = root.join("digest.luau");
    let state = root.join("argon-state");
    let result = Command::new(env!("CARGO_BIN_EXE_harness"))
        .args(["--root", root.to_str().unwrap(), "argon", "status", "--digest-luau"])
        .arg(&out)
        .env("ARGON_STATE_DIR", &state)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let status: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(status["studioConnected"], false, "{status}");
    assert_eq!(status["digestLuau"]["scripts"], 4, "{status}");
    let code = fs::read_to_string(&out).unwrap();
    let fake = r#"
local function node(class, name, source)
	return { class = class, Name = name, Source = source, children = {} }
end
local game = node("DataModel", "game")
local methods = {}
local function add(parent, child)
	parent.children[child.Name] = child
	child.Parent = parent
	return setmetatable(child, { __index = methods })
end
setmetatable(game, { __index = methods })
function methods:FindFirstChild(name) return self.children[name] end
function methods:IsA(class) return class == "LuaSourceContainer" and self.class ~= "Folder" or self.class == class end
function methods:GetFullName() return self.Parent and self.Parent ~= game and self.Parent:GetFullName() .. "." .. self.Name or self.Name end
function methods:GetService(name)
	if name == "RunService" then
		return { IsStudio = function() return true end, IsRunning = function() return false end }
	end
	return self.children[name]
end
local storage = add(game, node("ReplicatedStorage", "ReplicatedStorage"))
local packages = add(storage, node("Folder", "Packages"))
add(packages, node("ModuleScript", "Same", "return 1\n"))
add(packages, node("ModuleScript", "Edited", "return 2 -- edited in Studio\n"))
add(packages, node("ModuleScript", "Folder", "return 3\n"))
"#;
    let script = root.join("run.luau");
    fs::write(
        &script,
        format!("{fake}\nlocal report = (function(game)\n{code}\nend)(game)\nprint(report.Status, report.Checked, report.Matched, report.MismatchCount, report.MissingCount, report.Mismatched[1].File, report.Missing[1])\n"),
    )
    .unwrap();
    let text = lute_run(&lute, &script);
    assert!(
        text.contains("mismatch\t4\t2\t1\t1\tshared/src/ReplicatedStorage/Packages/Edited.luau\tshared/src/ReplicatedStorage/Packages/Absent.server.luau"),
        "{text}"
    );
}

#[test]
fn jest_codec_source_digests_round_trip_to_the_decoder() {
    let Some(lute) = lute_or_unrun("Codec round trip") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let codec = include_str!("../shared/test_support/Codec.luau");
    let script = tmp.path().join("codec.luau");
    fs::write(
        &script,
        format!(
            "local game = {{}}\nlocal Codec = (function()\n{codec}\nend)()\nlocal storage = {{ Name = \"ReplicatedStorage\", Parent = game }}\nlocal module = {{ Name = \"Odd/Name%\", Parent = storage }}\nlocal result = {{ id = \"jest-1\", status = \"pass\", passed = 1, failed = 0, skipped = 0, metrics = {{}},\n\tsources = {{ {{ instance = Codec.instancePath(module), digest = Codec.digest(\"return 1\\r\\nreturn 2\") }} }} }}\nfor _, record in Codec.records(\"SERVER\", \"JestDriver\", \"jest-1\", Codec.encode(result)) do\n\tprint(record)\nend\n"
        ),
    )
    .unwrap();
    let output = lute_run(&lute, &script);
    let mut collector = rblx_harness::buffer::Collector::new(None);
    collector.feed(&output);
    let records = collector.finish().unwrap();
    let source = &records[0].result.sources[0];
    assert_eq!(source.instance, "ReplicatedStorage/Odd%2FName%25");
    assert_eq!(
        source.digest,
        rblx_harness::source_digest::digest(b"return 1\nreturn 2")
    );
}
