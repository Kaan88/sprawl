use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

#[test]
fn the_sprawl_executable_serves_mcp_over_stdio() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sprawl"))
        .arg("--mcp")
        .env_remove("SPRAWL_MCP_DEBUG")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn().unwrap();

    let mut input = child.stdin.take().unwrap();
    for request in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": "list", "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}),
    ] {
        writeln!(input, "{request}").unwrap();
    }
    drop(input);

    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
    let replies: Vec<Value> = String::from_utf8(output.stdout).unwrap().lines()
        .map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(replies.len(), 3, "{replies:?}");
    assert_eq!(replies[0]["id"], 1);
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "sprawl");
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(replies[1]["id"], "list");
    let tools = replies[1]["result"]["tools"].as_array().unwrap();
    for expected in ["search", "scan_path", "set_filter"] {
        assert!(tools.iter().any(|tool| tool["name"] == expected), "{expected}");
    }
    assert_eq!(replies[2], json!({"jsonrpc": "2.0", "id": 2, "result": null}));
}
