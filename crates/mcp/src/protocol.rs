//! MCP JSON-RPC 2.0 server over `stdin`/`stdout`.

use std::io::{BufRead, Write};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::tools::{ToolDefinition, all_tools};
use crate::{BridgeClient, ToolOutcome};

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

impl JsonRpcResponse {
    fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: Some(result),
            error: None,
        }
    }

    fn err(id: Value, code: i64, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
            }),
        }
    }
}

/// Runs the MCP JSON-RPC loop reading one JSON message per line from `reader` and writing
/// responses to `writer`. Notifications (requests without `id`) produce no output.
pub fn serve_stdio<R: BufRead, W: Write>(
    reader: R,
    mut writer: W,
    bridge: &dyn BridgeClient,
) -> std::io::Result<()> {
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(req) => req,
            Err(err) => {
                let resp = JsonRpcResponse::err(Value::Null, -32700, format!("parse error: {err}"));
                write_line(&mut writer, &resp)?;
                continue;
            }
        };
        let Some(id) = req.id else {
            // JSON-RPC notification (e.g. `notifications/initialized`, `notifications/cancelled`):
            // never reply.
            continue;
        };
        let resp = handle_request(id, &req.method, req.params, bridge);
        write_line(&mut writer, &resp)?;
    }
    Ok(())
}

fn write_line<W: Write>(writer: &mut W, response: &JsonRpcResponse) -> std::io::Result<()> {
    let encoded = serde_json::to_string(response).map_err(std::io::Error::other)?;
    writer.write_all(encoded.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()
}

fn handle_request(
    id: Value,
    method: &str,
    params: Value,
    bridge: &dyn BridgeClient,
) -> JsonRpcResponse {
    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PROTOCOL_VERSION);
            let version = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
                requested
            } else {
                DEFAULT_PROTOCOL_VERSION
            };
            JsonRpcResponse::ok(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {
                        "tools": {
                            "listChanged": false
                        }
                    },
                    "serverInfo": {
                        "name": "cutframe-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": "Operate on the active Cutframe video project. All timestamps and durations use seconds. Every timeline edit is undoable in Cutframe with Ctrl+Z."
                }),
            )
        }
        "ping" => JsonRpcResponse::ok(id, json!({})),
        "tools/list" => JsonRpcResponse::ok(id, json!({ "tools": all_tools() })),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return JsonRpcResponse::err(id, -32602, "missing tool name");
            };
            let Some(tool) = all_tools().into_iter().find(|t| t.name == name) else {
                return JsonRpcResponse::err(id, -32602, format!("unknown tool '{name}'"));
            };
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            // A misspelt argument must not pass as "not given": the edit would look done.
            let outcome = match unknown_argument(&tool, &arguments) {
                Some(message) => ToolOutcome::error(message),
                None => bridge
                    .call_tool(name, arguments)
                    .unwrap_or_else(|err| ToolOutcome::error(err.to_string())),
            };
            JsonRpcResponse::ok(
                id,
                serde_json::to_value(outcome).unwrap_or_else(|_| json!({"isError": true})),
            )
        }
        _ => JsonRpcResponse::err(id, -32601, format!("method not found: {method}")),
    }
}

/// The error for the first argument the tool's (closed) schema does not list.
fn unknown_argument(tool: &ToolDefinition, arguments: &Value) -> Option<String> {
    let known = tool.input_schema["properties"].as_object()?;
    let unknown = arguments
        .as_object()?
        .keys()
        .find(|key| !known.contains_key(*key))?;
    let names = known.keys().map(String::as_str).collect::<Vec<_>>();
    Some(if names.is_empty() {
        format!("unknown argument '{unknown}': {} takes none", tool.name)
    } else {
        format!(
            "unknown argument '{unknown}': {} takes {}",
            tool.name,
            names.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::{BridgeError, ToolContent};

    struct FakeBridge {
        reply: Result<ToolOutcome, String>,
    }

    impl BridgeClient for FakeBridge {
        fn call_tool(&self, tool: &str, arguments: Value) -> Result<ToolOutcome, BridgeError> {
            match &self.reply {
                Ok(outcome) => Ok(outcome.clone()),
                Err(msg) => Err(BridgeError::Protocol(format!(
                    "{tool} failed with {arguments}: {msg}"
                ))),
            }
        }
    }

    #[test]
    fn handles_initialize_notification_list_and_call() {
        let input = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_project_summary","arguments":{}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"no_such_tool","arguments":{}}}"#,
        ]
        .join("\n");

        let bridge = FakeBridge {
            reply: Ok(ToolOutcome::text("{\"durationSec\":12.5}")),
        };
        let mut out = Vec::new();
        serve_stdio(Cursor::new(input), &mut out, &bridge).unwrap();

        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();

        // Notification produces no response -> 4 lines total.
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0]["id"], 1);
        assert_eq!(lines[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(lines[1]["id"], 2);
        assert!(
            lines[1]["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "capture_frame_at")
        );
        assert_eq!(lines[2]["id"], 3);
        assert_eq!(lines[2]["result"]["isError"], false);
        assert_eq!(lines[3]["id"], 4);
        assert_eq!(lines[3]["error"]["code"], -32602);
    }

    #[test]
    fn a_misspelt_argument_is_an_error_that_lists_the_right_ones() {
        let bridge = FakeBridge {
            reply: Ok(ToolOutcome::text("done")),
        };
        let call = |name: &str, arguments: Value| {
            let request = json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": name, "arguments": arguments }
            });
            let mut out = Vec::new();
            serve_stdio(Cursor::new(request.to_string()), &mut out, &bridge).unwrap();
            serde_json::from_slice::<Value>(&out).unwrap()["result"].clone()
        };

        let wrong = call("set_playhead", json!({ "atSec": 1, "atSeconds": 2 }));
        assert_eq!(wrong["isError"], true);
        assert_eq!(
            wrong["content"][0]["text"],
            "unknown argument 'atSeconds': set_playhead takes atSec"
        );
        let none = call("list_media", json!({ "kind": "video" }));
        assert_eq!(
            none["content"][0]["text"],
            "unknown argument 'kind': list_media takes none"
        );
        assert_eq!(
            call("set_playhead", json!({ "atSec": 1 }))["isError"],
            false
        );
    }

    #[test]
    fn image_content_and_bridge_errors_serialize_as_mcp_results() {
        let image_outcome = ToolOutcome {
            content: vec![
                ToolContent::Image {
                    data: "AAAA".into(),
                    mime_type: "image/png".into(),
                },
                ToolContent::Text {
                    text: "Frame at 1.0s".into(),
                },
            ],
            is_error: false,
        };
        let ok_bridge = FakeBridge {
            reply: Ok(image_outcome),
        };
        let mut out = Vec::new();
        let req = r#"{"jsonrpc":"2.0","id":"img","method":"tools/call","params":{"name":"capture_frame_at","arguments":{"atSec":1.0}}}"#;
        serve_stdio(Cursor::new(req), &mut out, &ok_bridge).unwrap();
        let parsed: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed["result"]["content"][0]["type"], "image");
        assert_eq!(parsed["result"]["content"][0]["mimeType"], "image/png");
        assert_eq!(parsed["result"]["content"][0]["data"], "AAAA");

        let err_bridge = FakeBridge {
            reply: Err("not running".into()),
        };
        let mut err_out = Vec::new();
        serve_stdio(Cursor::new(req), &mut err_out, &err_bridge).unwrap();
        let err_parsed: Value = serde_json::from_slice(&err_out).unwrap();
        assert_eq!(err_parsed["result"]["isError"], true);
    }
}
