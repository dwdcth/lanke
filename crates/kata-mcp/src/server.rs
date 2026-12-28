//! Stdio NDJSON JSON-RPC 2.0 MCP server loop.
//!
//! Strictly writes ONLY JSON-RPC frames to stdout; any diagnostics go to stderr.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

use crate::error::McpError;
use crate::protocol::{
    ERR_INTERNAL, ERR_INVALID_PARAMS, ERR_INVALID_REQUEST, ERR_METHOD_NOT_FOUND, ERR_PARSE,
    JsonRpcRequest, JsonRpcResponse, MCP_PROTOCOL_VERSION, SERVER_NAME, SERVER_VERSION,
};
use crate::resources::{list_resources, read_resource};
use crate::session::McpGameSession;
use crate::tools::{call_tool, list_tools};

pub struct McpServer {
    pub session: McpGameSession,
}

impl McpServer {
    pub fn new(session: McpGameSession) -> Self {
        Self { session }
    }

    /// Run the NDJSON request/response loop until EOF on `reader`.
    pub fn run_stdio<R: BufRead, W: Write>(
        &mut self,
        mut reader: R,
        mut writer: W,
    ) -> Result<(), McpError> {
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line)?;
            if n == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(resp) = self.handle_line(trimmed) {
                let encoded = serde_json::to_string(&resp)?;
                writeln!(writer, "{encoded}")?;
                writer.flush()?;
            }
        }
        Ok(())
    }

    /// Handle a single JSON-RPC line. Returns `None` for notifications (no `id`).
    pub fn handle_line(&mut self, line: &str) -> Option<JsonRpcResponse> {
        let req: JsonRpcRequest = match serde_json::from_str(line) {
            Ok(r) => r,
            Err(e) => {
                return Some(JsonRpcResponse::err(
                    Value::Null,
                    ERR_PARSE,
                    format!("parse error: {e}"),
                    None,
                ));
            }
        };
        if req.jsonrpc != "2.0" {
            let id = req.id.unwrap_or(Value::Null);
            return Some(JsonRpcResponse::err(
                id,
                ERR_INVALID_REQUEST,
                "jsonrpc must be '2.0'",
                None,
            ));
        }

        // Notifications have no `id` and must not emit a response.
        let id = req.id?;
        let params = req.params.unwrap_or_else(|| json!({}));

        let resp = match req.method.as_str() {
            "initialize" => {
                let client_proto = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or(MCP_PROTOCOL_VERSION);
                JsonRpcResponse::ok(
                    id,
                    json!({
                        "protocolVersion": client_proto,
                        "capabilities": {
                            "tools": { "listChanged": false },
                            "resources": { "subscribe": false, "listChanged": false }
                        },
                        "serverInfo": {
                            "name": SERVER_NAME,
                            "version": SERVER_VERSION
                        },
                        "instructions": "KaTrain-RS Go/Baduk MCP server. Call `new_game` or `load_sgf`, inspect with `get_board`, play with `play_move`, evaluate with `analyze_position`, or play against 17 KaTrain AI bots via `ai_move`."
                    }),
                )
            }
            "ping" => JsonRpcResponse::ok(id, json!({})),
            "tools/list" => {
                let tools = list_tools();
                JsonRpcResponse::ok(id, json!({ "tools": tools }))
            }
            "tools/call" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(JsonRpcResponse::err(
                        id,
                        ERR_INVALID_PARAMS,
                        "tools/call requires string `name`",
                        None,
                    ));
                };
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match call_tool(&mut self.session, name, &args) {
                    Ok(result) => JsonRpcResponse::ok(id, result),
                    Err(McpError::InvalidParams(msg)) => {
                        JsonRpcResponse::err(id, ERR_INVALID_PARAMS, msg, None)
                    }
                    Err(err) => JsonRpcResponse::err(id, ERR_INTERNAL, err.to_string(), None),
                }
            }
            "resources/list" => {
                let resources = list_resources();
                JsonRpcResponse::ok(id, json!({ "resources": resources }))
            }
            "resources/read" => {
                let Some(uri) = params.get("uri").and_then(Value::as_str) else {
                    return Some(JsonRpcResponse::err(
                        id,
                        ERR_INVALID_PARAMS,
                        "resources/read requires string `uri`",
                        None,
                    ));
                };
                match read_resource(&self.session, uri) {
                    Ok(result) => JsonRpcResponse::ok(id, result),
                    Err(McpError::InvalidParams(msg)) => {
                        JsonRpcResponse::err(id, ERR_INVALID_PARAMS, msg, None)
                    }
                    Err(err) => JsonRpcResponse::err(id, ERR_INTERNAL, err.to_string(), None),
                }
            }
            other => JsonRpcResponse::err(
                id,
                ERR_METHOD_NOT_FOUND,
                format!("method not found: {other}"),
                None,
            ),
        };
        Some(resp)
    }
}
