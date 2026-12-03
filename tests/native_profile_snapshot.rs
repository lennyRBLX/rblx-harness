use std::{fs, process::Command};

#[test]
fn profile_snapshot_saves_package_exports_and_cleans_up() {
    let root = tempfile::tempdir().unwrap();
    let script = root.path().join("snapshot.luau");
    let capture = include_str!("../shared/test_support/MicroProfilerCapture.luau");
    let fixture = include_str!("fixtures/microprofiler-snapshot.luau");
    let checks = r#"
local entry = capture.Stage("token")
capture.RunAsync(entry, "Edit", 0.5, 32)
if failure == "" then
	assert(entry.status == "complete", entry.error)
	assert(table.concat(calls, ",") == "new,capture,disable,viewer,html,destroy")
	local report = json.deserialize(entry.exports.report)
	assert(report.frames[1].frame_id == 100 and report.frames[1].absolute_frame_id == 200)
	assert(report.frames[1].end_ms == 16 and report.frames[1].gpu_partial)
	assert(report.worst_frames[1].frame_id == 101 and report.worst_frames[1].gpu_active_ms == 5)
	assert(report.worst_frames[1].script_scopes[1].Name == "Script")
	assert(report.worst_frames[1].cpu_open_scopes == 2 and report.worst_frames[1].cpu_unmatched_exits == 1)
	assert(#report.memory_counters == 1 and report.memory_counters[1].name == "/memory/LuaHeap"
		and report.memory_counters[1].value_bytes == 50)
	local viewer = json.deserialize(entry.exports.viewer_data)
	assert(viewer.Harness.Frames[2].AbsoluteFrameId == 201 and viewer.Harness.Side == "Edit")
	assert(viewer.Harness.Memory[1].Samples[1].Value == 50)
	assert(entry.exports.html == "<!doctype html>")
else
	assert(entry.status == "failed" and entry.error:find(failure))
	assert(calls[3] == "disable" and calls[#calls] == "destroy")
	assert(not entry.exports)
end
capture.Release("token")
assert(capture.Get("token") == nil and entry.exports == nil)
"#;
    let lute = rblx_harness::gates::bundled_tool("lute");
    for failure in ["", "capture", "disable", "export"] {
        fs::write(
            &script,
            format!(
                "local failure = {failure:?}\n{fixture}\nlocal capture = (function()\n{capture}\nend)()\n{checks}"
            ),
        )
        .unwrap();
        let output = Command::new(&lute)
            .arg("run")
            .arg(&script)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{failure}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
