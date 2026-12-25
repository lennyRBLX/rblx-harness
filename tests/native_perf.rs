use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::Path, process::Command};

#[derive(Deserialize)]
struct Fixtures {
    cases: Vec<Fixture>,
}

#[derive(Deserialize)]
struct Fixture {
    name: String,
    rules: BTreeSet<String>,
    source: String,
}

#[test]
fn performance_audit_checks_microprofiler_capture_lifecycle() {
    if !Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tools/bin/lute")
        .is_file()
    {
        println!("UNRUN|performance rule cases require tools/bin/lute");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let home = temp.path().join("home");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&home).unwrap();
    let fixtures: Fixtures =
        toml::from_str(include_str!("fixtures/microprofiler-audit.toml")).unwrap();
    let paths = fixtures
        .cases
        .iter()
        .map(|case| format!("ReplicatedStorage/{}", case.name))
        .collect::<Vec<_>>();
    let mut scripts: Vec<_> = fixtures
        .cases
        .iter()
        .zip(&paths)
        .map(|(case, path)| json!({"path": path, "class": "ModuleScript", "source": case.source}))
        .collect();
    let lookup = "ReplicatedStorage/Lookup";
    let broken = "ReplicatedStorage/Broken";
    // Two runs of literal-width bit calls repeat in loops: one of writes, one of reads.
    let bit_loop = "ReplicatedStorage/BitLoop";
    // The same calls outside a loop, with run-time widths, or too wide for one word.
    let bit_clear = "ReplicatedStorage/BitClear";
    for (path, source) in [
        (
            bit_loop,
            "for i = 1, 8 do\n\tbuffer.writebits(b, o, 5, kind)\n\to += 5\n\tbuffer.writebits(b, o, 3, team)\n\to += 3\nend\nwhile live do\n\tlocal x, z = buffer.readbits(b, 0, 12), buffer.readbits(b, 12, 12)\n\tuse(x, z)\nend\n",
        ),
        (
            bit_clear,
            "buffer.writebits(b, 0, 5, kind)\nbuffer.writebits(b, 5, 3, team)\nfor i = 1, 8 do\n\tbuffer.writebits(b, o, width, kind)\n\tbuffer.writebits(b, o, width, team)\nend\nfor i = 1, 8 do\n\tbuffer.writebits(b, 0, 20, kind)\n\tbuffer.writebits(b, 20, 20, team)\nend\n",
        ),
        (lookup, "return table.find({1, 2}, 2)\n"),
        (broken, "local unfinished =\n"),
    ] {
        scripts.push(json!({"path": path, "class": "ModuleScript", "source": source}));
    }
    let state = temp.path().join("studio.json");
    fs::write(
        &state,
        json!({"place_id": 4242, "scripts": scripts}).to_string(),
    )
    .unwrap();
    let studio = format!(
        "/usr/bin/python3 '{}' '{}'",
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/guards/fake_studio.py")
            .display(),
        state.display()
    );
    let check = |paths: &[&str]| -> Value {
        let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
        command
            .arg("--root")
            .arg(&root)
            .args(["check", "studio", "--only", "performance", "--json"])
            .args(["--studio-id", "fake", "--mcp-cmd", &studio])
            .env("HOME", &home)
            .env("RBLX_HARNESS_TESTING", "1");
        for path in paths {
            command.args(["--path", path]);
        }
        let out = command.output().unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"))
    };
    let mut named: Vec<&str> = paths.iter().map(String::as_str).collect();
    named.extend([lookup, bit_loop, bit_clear]);
    let report = check(&named);
    assert_eq!(report["blocked"], true, "{report}");
    assert_eq!(report["rules"][0]["family"], "performance", "{report}");
    let findings = report["rules"][0]["findings"].as_array().unwrap();
    for (case, path) in fixtures.cases.iter().zip(&paths) {
        let mut observed = BTreeSet::new();
        for finding in findings
            .iter()
            .filter(|finding| finding["instance_path"] == *path)
        {
            let id = finding["id"].as_str().unwrap();
            let error = match id {
                "OPT24" | "OPT25" => true,
                "OPT26" => false,
                "GATE4" => panic!("{}: {finding}", case.name),
                _ => continue,
            };
            assert_eq!(finding["error"], error, "{finding}");
            observed.insert(id.to_owned());
        }
        assert_eq!(observed, case.rules, "{}: {report}", case.name);
    }
    let found = |id: &str| {
        findings
            .iter()
            .find(|f| f["instance_path"] == lookup && f["id"] == id)
    };
    assert_eq!(
        found("OPT21").map(|f| &f["error"]),
        Some(&json!(false)),
        "{report}"
    );
    let bit_notes: Vec<&Value> = findings
        .iter()
        .filter(|f| f["instance_path"] == bit_loop && f["id"] == "OPT21")
        .collect();
    assert_eq!(bit_notes.len(), 2, "{report}");
    for (note, line, said) in [
        (bit_notes[0], 2, "write the word once"),
        (bit_notes[1], 8, "read the word once"),
    ] {
        assert_eq!(note["error"], false, "{note}");
        assert_eq!(note["line"], line, "{note}");
        assert!(note.to_string().contains(said), "{note}");
    }
    assert!(
        !findings.iter().any(|f| f["instance_path"] == bit_clear),
        "{report}"
    );
    // A script the checker cannot parse blocks instead of reading clear.
    let report = check(&[broken]);
    assert_eq!(report["blocked"], true, "{report}");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}
