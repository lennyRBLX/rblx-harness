use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
};

fn send(stream: &mut impl Write, message: Value) {
    writeln!(stream, "{message}").unwrap();
    stream.flush().unwrap();
}

fn reply(stream: &mut impl BufRead, id: u32) -> Value {
    loop {
        let mut line = String::new();
        assert!(
            stream.read_line(&mut line).unwrap() > 0,
            "MCP closed before reply {id}"
        );
        let message: Value = serde_json::from_str(&line).unwrap();
        if message["id"] == id {
            assert!(message.get("error").is_none(), "{message}");
            return message["result"].clone();
        }
    }
}

#[allow(dead_code)]
pub fn call(root: &Path, home: &Path, name: &str, arguments: Value) -> Value {
    call_env(root, home, &[], name, arguments)
}

/// `call` with extra environment variables for the server.
#[allow(dead_code)]
pub fn call_env(
    root: &Path,
    home: &Path,
    envs: &[(&str, &str)],
    name: &str,
    arguments: Value,
) -> Value {
    let mut server = Command::new(env!("CARGO_BIN_EXE_harness"))
        .envs(envs.iter().copied())
        .env("HOME", home)
        .env("USERPROFILE", home)
        .arg("--root")
        .arg(root)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut writer = server.stdin.take().unwrap();
    let mut reader = BufReader::new(server.stdout.take().unwrap());
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","clientInfo":{"name":"harness-test","version":"1"},"capabilities":{}
        }}),
    );
    assert!(reply(&mut reader, 1)["capabilities"]["tools"].is_object());
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    );
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":name,"arguments":arguments}}),
    );
    let result = reply(&mut reader, 2);
    drop(writer);
    assert!(server.wait().unwrap().success());
    result
}

/// The server's `tools/list` result: every tool with its schemas and hints.
#[allow(dead_code)]
pub fn list_tools(root: &Path, home: &Path) -> Value {
    let mut server = Command::new(env!("CARGO_BIN_EXE_harness"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("RBLX_HARNESS_TESTING", "1")
        .arg("--root")
        .arg(root)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut writer = server.stdin.take().unwrap();
    let mut reader = BufReader::new(server.stdout.take().unwrap());
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","clientInfo":{"name":"harness-test","version":"1"},"capabilities":{}
        }}),
    );
    let info = reply(&mut reader, 1);
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    );
    send(
        &mut writer,
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
    );
    let mut result = reply(&mut reader, 2);
    result["instructions"] = info["instructions"].clone();
    drop(writer);
    assert!(server.wait().unwrap().success());
    result
}
