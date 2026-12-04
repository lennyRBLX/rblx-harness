use rblx_harness::source_digest::digest;
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

fn run(args: &[&str]) -> Output {
    run_in(None, args, None)
}

/// Runs the harness in `dir` (an otherwise empty directory when given), feeding `stdin`.
fn run_in(dir: Option<&Path>, args: &[&str], stdin: Option<&[u8]>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let mut child = command.spawn().expect("start harness");
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(stdin.unwrap_or_default()).unwrap();
    drop(pipe);
    child.wait_with_output().unwrap()
}

/// The Luau a generator printed to stdout.
fn generate_in(dir: &Path, args: &[&str], stdin: Option<&[u8]>) -> String {
    let result = run_in(Some(dir), args, stdin);
    assert!(
        result.status.success(),
        "harness failed: {}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).expect("generated command")
}

fn assert_empty(dir: &Path) {
    let left: Vec<_> = fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect();
    assert!(left.is_empty(), "files written: {left:?}");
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
    // Inputs arrive inline or on stdin and the Luau leaves on stdout: the working directory
    // stays empty throughout.
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let old_bytes = b"return {Value = \"old\"}\r\n";
    let new_bytes = "return {Value = \"炎\"}\r\n".as_bytes();
    let old_digest = digest(old_bytes);
    let target = r#"["ReplicatedStorage", "Quoted\".炎"]"#;

    let args = [
        "studio",
        "reload",
        "patch",
        "--side",
        "Server",
        "--session",
        "HR1",
        "--path",
        target,
        "--source",
        "-",
        "--expected-digest",
        &old_digest,
        "--revision",
        "0",
        "--audited",
    ];
    let patch = generate_in(dir, &args, Some(new_bytes));
    assert_eq!(
        assigned_bytes(&patch, "local ExpectedDigest = "),
        old_digest.as_bytes()
    );
    assert_eq!(assigned_bytes(&patch, "Candidate.Source = "), new_bytes);
    assert!(patch.contains("ExpectedRevision = 0"));
    assert!(!patch.contains("return {Value = \\034old"), "expected source leaked");
    for guard in [
        "assert(State.Revision == Request.ExpectedRevision",
        "assert(Digest(Target.Source) == ExpectedDigest",
        "assert(Editor:GetEditorSource(Target) == Target.Source",
        "assert(State.Status ~= \"Pending\"",
    ] {
        before(&patch, guard, "local Candidate = Target:Clone()");
    }
    before(&patch, "local function Digest(", "assert(Digest(Target.Source)");
    before(&patch, "Candidate.Source = ", "Root.Command:Invoke(Request)");
    assert!(patch.contains("if not Success then\n    Candidate:Destroy()"));
    assert!(!patch.contains("Target.Source = "));
    assert!(patch.contains("Ambiguous path segment"));
    assert!(patch.contains("Quoted\\034.\\231\\130\\142"));
    // The inline form produces the same command apart from the request id.
    let inline = {
        let mut inline = args.to_vec();
        let source = std::str::from_utf8(new_bytes).unwrap();
        inline[10] = source;
        generate_in(dir, &inline, None)
    };
    assert_eq!(
        assigned_bytes(&inline, "Candidate.Source = "),
        new_bytes,
        "inline source"
    );

    let undo = generate_in(
        dir,
        &[
            "studio", "reload", "undo", "--side", "Server", "--session", "HR1", "--path", "-",
            "--revision", "1",
        ],
        Some(target.as_bytes()),
    );
    assert!(undo.contains("ExpectedRevision = 1"));
    assert!(undo.contains("Root.Command:Invoke(Request)"));
    assert!(!undo.contains("Target.Source = "));
    let bootstrap = generate_in(
        dir,
        &["studio", "reload", "bootstrap", "--side", "Client", "--session", "HR1"],
        None,
    );
    assert!(bootstrap.contains("PlayerScripts"));
    assert!(bootstrap.contains("Instance.new(\"LocalScript\")"));
    let snapshot = generate_in(
        dir,
        &["studio", "source", "snapshot", "--side", "Edit", "--path", target],
        None,
    );
    assert!(snapshot.contains("return {Path = Target:GetFullName(), StoredDigest = Digest(Stored), EditorDigest = Digest(Draft), DraftMatches = Draft == Stored}"));
    assert!(!snapshot.contains("Target.Source = "));
    assert!(!snapshot.contains("Stored = Target.Source,"));
    assert_empty(dir);

    // Persist goes through the batch writer and needs a Studio target.
    let persist = run_in(
        Some(dir),
        &[
            "studio", "source", "persist", "--path", target, "--expected-digest", &old_digest,
            "--source", "-",
        ],
        Some(new_bytes),
    );
    assert_eq!(persist.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&persist.stdout).contains("--studio-id"));

    let mut refusals: Vec<(String, Vec<&str>, Option<&[u8]>)> = Vec::new();
    for (flag, replacement) in [
        ("--session", Some("bad/ID")),
        ("--revision", Some("-1")),
        ("--side", Some("Edit")),
        ("--expected-digest", Some("fnv1a32:zz:1")),
        ("--path", Some("-")),
        ("--audited", None),
    ] {
        let mut invalid = args.to_vec();
        let index = invalid.iter().position(|arg| *arg == flag).unwrap();
        if let Some(value) = replacement {
            invalid[index + 1] = value;
        } else {
            invalid.remove(index);
        }
        refusals.push((flag.to_string(), invalid, Some(new_bytes)));
    }
    for removed in [["--expected", "x"], ["--path-file", "x"], ["--output", "x"]] {
        let mut invalid = args.to_vec();
        invalid.extend(removed);
        refusals.push((removed[0].to_string(), invalid, Some(new_bytes)));
    }
    for invalid_path in ["[]", "[\"\"]", "[42]", "not-json"] {
        let mut invalid = args.to_vec();
        invalid[8] = invalid_path;
        refusals.push((format!("path {invalid_path}"), invalid, Some(new_bytes)));
    }
    let mut singleton_source = args.to_vec();
    singleton_source.extend(["--mode", "singleton", "--pairs", "[{\"find\":\"a\",\"replace\":\"b\"}]"]);
    refusals.push(("singleton with --source".into(), singleton_source, Some(new_bytes)));
    for (name, invalid, stdin) in refusals {
        let result = run_in(Some(dir), &invalid, stdin);
        assert!(!result.status.success(), "accepted invalid {name}");
        assert!(result.stdout.is_empty(), "invalid {name} printed Luau");
    }
    assert_empty(dir);
}

/// A fake StudioMCP over a JSON state file (tests/fixtures/studio_link/fake_studio.py).
struct FakeStudio {
    _dir: tempfile::TempDir,
    state: std::path::PathBuf,
}

impl FakeStudio {
    fn new(scripts: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("studio.json");
        fs::write(&state, json!({"place_id": 7, "scripts": scripts}).to_string()).unwrap();
        Self { _dir: dir, state }
    }

    fn cmd(&self) -> String {
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/studio_link/fake_studio.py");
        format!("/usr/bin/python3 '{}' '{}'", script.display(), self.state.display())
    }

    fn state(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.state).unwrap()).unwrap()
    }

    fn source(&self, path: &str) -> String {
        self.state()["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["path"] == path)
            .map(|s| s["source"].as_str().unwrap().to_string())
            .unwrap()
    }

    fn calls(&self) -> Vec<String> {
        self.state()["calls"]
            .as_array()
            .map(|c| c.iter().map(|v| v.as_str().unwrap().to_string()).collect())
            .unwrap_or_default()
    }

    fn clear_calls(&self) {
        let mut state = self.state();
        state["calls"] = json!([]);
        fs::write(&self.state, state.to_string()).unwrap();
    }

    fn set_source(&self, path: &str, text: &str) {
        let mut state = self.state();
        for script in state["scripts"].as_array_mut().unwrap() {
            if script["path"] == path {
                script["source"] = json!(text);
            }
        }
        fs::write(&self.state, state.to_string()).unwrap();
    }
}

#[test]
fn source_persist_commits_once_through_the_batch_writer_with_digest_cas() {
    let old = "local m = {}\r\nfunction m.Price()\r\n\treturn 10\r\nend\r\nreturn m\r\n";
    let accepted = old.replace("return 10", "return 25");
    let path = "ReplicatedStorage/Shop";
    let fake = FakeStudio::new(json!([
        {"path": path, "class": "ModuleScript", "source": old},
        {"path": "ReplicatedStorage/Other", "class": "ModuleScript", "source": "return 1\n"},
    ]));
    let cwd = tempfile::tempdir().unwrap();
    let cmd = fake.cmd();
    let target = r#"["ReplicatedStorage","Shop"]"#;
    let old_digest = digest(old.as_bytes());
    let persist = |extra: &[&str], stdin: Option<&[u8]>| {
        let mut args = vec![
            "studio", "source", "persist", "--studio-id", "fake", "--mcp-cmd", &cmd, "--path",
            target,
        ];
        args.extend_from_slice(extra);
        run_in(Some(cwd.path()), &args, stdin)
    };
    let text = |o: &Output| {
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    };

    // Accepted source on stdin: one commit, carrying the expected digest.
    let result = persist(
        &["--expected-digest", &old_digest, "--source", "-"],
        Some(accepted.as_bytes()),
    );
    assert!(result.status.success(), "{}", text(&result));
    assert_eq!(fake.calls(), ["commit:commit"]);
    assert_eq!(fake.source(path), accepted);
    let reply: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(reply["status"], "committed");
    assert_eq!(reply["digest"], digest(accepted.as_bytes()));
    assert!(!text(&result).contains("return 25"), "source echoed");

    // The same digest is now stale: the commit refuses and writes nothing.
    fake.clear_calls();
    let stale = persist(
        &["--expected-digest", &old_digest, "--source", old],
        None,
    );
    assert_eq!(stale.status.code(), Some(2), "{}", text(&stale));
    assert!(text(&stale).contains("digest-mismatch"), "{}", text(&stale));
    assert_eq!(fake.calls(), ["commit:commit"]);
    assert_eq!(fake.source(path), accepted);

    // Pairs apply to the source read from Studio, then one commit with the same CAS.
    fake.clear_calls();
    let pairs = r#"[{"find": "return 25", "replace": "return 30"}]"#;
    let current = digest(accepted.as_bytes());
    let result = persist(&["--expected-digest", &current, "--pairs", "-"], Some(pairs.as_bytes()));
    assert!(result.status.success(), "{}", text(&result));
    assert_eq!(fake.source(path), accepted.replace("return 25", "return 30"));
    let calls = fake.calls();
    assert_eq!(calls.iter().filter(|c| c.starts_with("commit:")).count(), 1, "{calls:?}");
    assert_eq!(calls.last().unwrap(), "commit:commit");
    assert!(calls.iter().all(|c| c.starts_with("read:") || c == "commit:commit"));

    // A pair that misses, or a digest that Studio no longer has, refuses before any commit.
    fake.clear_calls();
    let now = digest(fake.source(path).as_bytes());
    let missing = persist(
        &["--expected-digest", &now, "--pairs", r#"[{"find":"return 99","replace":"x"}]"#],
        None,
    );
    assert_eq!(missing.status.code(), Some(2), "{}", text(&missing));
    assert!(text(&missing).contains("matches zero times"));
    fake.set_source(path, "return {}\n");
    let changed = persist(
        &["--expected-digest", &now, "--pairs", r#"[{"find":"return","replace":"x"}]"#],
        None,
    );
    assert_eq!(changed.status.code(), Some(2), "{}", text(&changed));
    assert!(text(&changed).contains("digest-mismatch"));
    assert!(fake.calls().iter().all(|c| c.starts_with("read:")));
    assert_eq!(fake.source(path), "return {}\n");

    // Malformed requests never reach Studio.
    fake.clear_calls();
    for extra in [
        vec!["--expected-digest", "nope", "--source", "x"],
        vec!["--expected-digest", now.as_str()],
        vec!["--expected-digest", now.as_str(), "--source", "x", "--pairs", "[]"],
        vec!["--expected-digest", now.as_str(), "--source", "-", "--pairs", "-"],
    ] {
        let result = persist(&extra, Some(b"x"));
        assert!(!result.status.success(), "accepted {extra:?}");
    }
    assert!(fake.calls().is_empty());
    assert_empty(cwd.path());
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
    let cwd = tempfile::tempdir().unwrap();
    let dir = cwd.path();
    let old = "local m = { Count = 0 }\nfunction m:Price()\n\treturn 10\nend\nfunction m:Buy()\n\tself.Count += 1\n\treturn self:Price()\nend\nreturn m\n";
    let patched = old.replace("return 10", "return 25");
    let second = old.replace("return 10", "return 30");
    let expected = digest(old.as_bytes());
    let target = r#"["ReplicatedStorage", "Shop"]"#;
    let pairs = |find: &str, replace: &str| json!([{"find": find, "replace": replace}]).to_string();
    let base = |action: &str| -> Vec<String> {
        ["studio", "reload", action, "--side", "Server", "--session", "HRS"]
            .map(String::from)
            .to_vec()
    };
    let gen = |args: Vec<String>, stdin: Option<&[u8]>| {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        generate_in(dir, &args, stdin)
    };
    let with_target = |action: &str, extra: &[&str], stdin: Option<&[u8]>| {
        let mut args = base(action);
        args.extend(["--path".into(), target.into()]);
        args.extend(extra.iter().map(|s| s.to_string()));
        gen(args, stdin)
    };
    // Pairs arrive on stdin, the way an MCP client or agent pipes them.
    let patch = |revision: &str, pairs: &str| {
        with_target(
            "patch",
            &[
                "--mode", "singleton", "--pairs", "-", "--expected-digest", &expected,
                "--revision", revision, "--audited",
            ],
            Some(pairs.as_bytes()),
        )
    };
    let undo = |revision: &str| with_target("undo", &["--revision", revision], None);
    let commands = [
        ("bootstrap", gen(base("bootstrap"), None)),
        ("poll", gen(base("poll"), None)),
        ("status", with_target("status", &[], None)),
        ("patch", patch("0", &pairs("return 10", "return 25"))),
        ("undo", undo("1")),
        ("zero", patch("2", &pairs("return 99", "return 1"))),
        ("many", patch("2", &pairs("self", "this"))),
        ("second", patch("2", &pairs("return 10", "return 30"))),
        ("undo3", undo("3")),
    ];
    let generated = commands.iter().find(|(n, _)| *n == "patch").unwrap();
    assert!(generated.1.contains("PatchCore.ApplyPairs(BaseSource, Pairs)"));
    assert!(generated.1.contains(&format!("local ExpectedDigest = \"{expected}\"")));
    before(
        &generated.1,
        "PatchCore.ApplyPairs(BaseSource, Pairs)",
        "local Candidate = Target:Clone()",
    );
    // Singleton mode takes pairs, not a whole source, and rejects malformed pairs.
    let mut args = base("patch");
    args.extend(
        [
            "--path", target, "--mode", "singleton", "--pairs", "-", "--expected-digest",
            &expected, "--revision", "0", "--audited",
        ]
        .map(String::from),
    );
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let invalid = pairs("", "x");
    assert!(
        !run_in(Some(dir), &refs, Some(invalid.as_bytes())).status.success(),
        "empty find accepted"
    );
    let mut with_source = refs.clone();
    with_source.extend(["--source", "return {}"]);
    let first = pairs("return 10", "return 25");
    assert!(
        !run_in(Some(dir), &with_source, Some(first.as_bytes())).status.success(),
        "singleton with --source accepted"
    );
    assert_empty(dir);

    // The driver holds only harness assets; the generated commands and the module sources
    // arrive over loopback, so no script source is written to disk.
    let core = include_str!("../tools/hot_reload/PatchCore.luau");
    let bridge = include_str!("../tools/hot_reload/Bridge.server.luau");
    let fixture = include_str!("fixtures/hot_reload_singleton.luau");
    let driver = format!(
        "local json = require(\"@std/json\")\nlocal luau = require(\"@std/luau\")\nlocal net = require(\"@std/net\")\nlocal ARGS = {{ ... }}\nlocal response = net.request(ARGS[3] .. \"/input\")\nassert(response.ok, \"loopback input unavailable\")\nlocal input = json.deserialize(response.body) :: any\nlocal Core = (function()\n{core}\nend)()\nlocal Bridge = function(game, script, require, typeof, task)\n{bridge}\nend\nlocal commands = {{}}\nfor name, code in input.commands do\n\tif type(name) == \"string\" then\n\t\tcommands[name] = luau.load(luau.compile(\"return function(game, Instance)\\n\" .. code .. \"\\nend\"), name, setmetatable({{}}, {{ __index = _G }}))()\n\tend\nend\nlocal run = (function()\n{fixture}\nend)()\nrun(Core, Bridge, commands, input.old, input.patched, input.second)\n"
    );
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("singleton_driver.luau");
    fs::write(&path, driver).unwrap();
    let input = json!({
        "commands": commands.iter().map(|(n, c)| (n.to_string(), json!(c))).collect::<serde_json::Map<_, _>>(),
        "old": old, "patched": patched, "second": second,
    });
    let result = rblx_harness::studio_write::run_lute_loopback(
        &lute,
        &path,
        &input,
        std::time::Duration::from_secs(60),
    )
    .unwrap();
    let text = format!("{}{}", result.stdout, result.stderr);
    assert!(result.success, "{text}");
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

#[test]
fn runner_keeps_the_first_failure_and_only_formats_recorded_reasons() {
    let Some(lute) = lute_or_unrun("Runner failures") else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("runner.luau");
    let codec = include_str!("../shared/test_support/Codec.luau");
    let runner = include_str!("../shared/test_support/Runner.luau");
    let fixture = r#"
local attributes = { Ready = true, Collected = true }
local driver = { Name = "Driver" }
function driver:GetAttribute(name) return attributes[name] end
function driver:SetAttribute(name, value) attributes[name] = value end
local function run(id, workload)
    attributes.RunId = id
    return Runner.run(driver, {id = id, workload = workload})
end

run("failure", function(context)
    context:check(true, function() error("a passing reason was evaluated") end)
    context:check(false, function() return "Example.Module:42: FIRST the relevant detail\nignored trace" end, "FIRST")
    context:within("DISTANCE", 15, 10, 2)
    context:check(false, "LAST detail", "LAST")
end)
run("passing", function(context)
    context:within("DISTANCE", 11, 10, 2)
end)
run("bounded", function(context)
    for i = 1, 17 do
        context:check(false, function()
            assert(i < 17, "a dropped reason was evaluated")
            return "bounded"
        end)
    end
end)
"#;
    fs::write(&script, format!(
        "local Codec = (function()\n{codec}\nend)()\nlocal game = {{GetService = function() return {{IsServer = function() return true end}} end}}\nlocal script = {{Parent = {{Codec = Codec, MicroProfilerCapture = {{}}}}}}\nlocal require = function(value) return value end\nlocal task = {{spawn = function(fn) local thread = coroutine.create(fn) assert(coroutine.resume(thread)) return thread end}}\nlocal Runner = (function()\n{runner}\nend)()\n{fixture}"
    )).unwrap();
    let output = lute_run(&lute, &script);
    let mut collector = rblx_harness::buffer::Collector::new(None);
    collector.feed(&output);
    let records = collector.finish().unwrap();
    let result = &records[0].result;
    assert_eq!(result.failed, 3);
    assert_eq!(result.reason, "FIRST the relevant detail");
    assert_eq!(result.failures.len(), 3);
    assert_eq!(result.failures[1].id, "DISTANCE");
    assert_eq!(result.failures[1].reason, "DISTANCE Δ=5 limit 2");
    let passing = output
        .lines()
        .find(|line| line.contains("|passing|"))
        .unwrap();
    let v1_len = b"HTB1\nR\tpassing\tpass\t1\t0\t0\t-\n".len();
    assert_eq!(
        passing.split('|').nth(7).unwrap().parse::<usize>().unwrap(),
        v1_len
    );
    assert!(records[1].result.failures.is_empty());
    assert_eq!(records[2].result.failed, 17);
    assert_eq!(records[2].result.failures.len(), 16);
}

#[test]
fn studio_map_records_the_open_place_and_refuses_local_or_unsaved_places() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("game");
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("manifest.json"),
        r#"{"schema":1,"places":["Lobby","Match"],"assets":[]}"#,
    )
    .unwrap();
    fs::write(root.join("AGENTS.md"), "# Game\n\n## places\n\n- Lobby\n- Match\n").unwrap();
    let state = tmp.path().join("studio.json");
    let write_state = |studio: Value| {
        let mut value = json!({"place_id": 1001, "scripts": []});
        if !studio.is_null() {
            value["studios"] = json!([studio]);
        }
        fs::write(&state, value.to_string()).unwrap();
    };
    let cmd = format!(
        "/usr/bin/python3 '{}' '{}'",
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/lsp/fake_studio.py")
            .display(),
        state.display()
    );
    let root_arg = root.to_str().unwrap();
    let map = |name: &str| {
        let out = run(&["--root", root_arg, "studio", "map", name, "--mcp-cmd", &cmd]);
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.code(), text)
    };
    let agents = || fs::read_to_string(root.join("AGENTS.md")).unwrap();

    write_state(Value::Null);
    let (code, text) = map("Arena");
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("map|REFUSED|Arena is not a manifest place"), "{text}");

    let (code, text) = map("Lobby");
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(text.trim(), "place|Lobby|1001|universe=1|added");
    assert!(agents().contains("## places\n\nLobby|1001\n- Match\n"), "{}", agents());
    let (code, text) = map("Lobby");
    assert_eq!(code, Some(0), "{text}");
    assert!(text.ends_with("|unchanged\n"), "{text}");

    // One PlaceId names one place.
    let (code, text) = map("Match");
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("map|REFUSED|PlaceId 1001 is already mapped to Lobby"), "{text}");

    // Local files and unsaved places are refused before AGENTS.md changes.
    let before = agents();
    for (studio, cause) in [
        (json!({"id": "fake", "placeId": 2002, "file": "/tmp/Match.rbxl"}), "local-place"),
        (json!({"id": "fake", "placeId": 2002, "persistedToCloud": false}), "unsaved-place"),
    ] {
        write_state(studio);
        let (code, text) = map("Match");
        assert_eq!(code, Some(2), "{text}");
        assert!(text.contains(&format!("map|REFUSED|{cause}")), "{text}");
        assert_eq!(agents(), before);
    }
}
