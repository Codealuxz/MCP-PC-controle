use serde_json::{json, Value};

pub type ToolResult = Result<Vec<Value>, Box<dyn std::error::Error>>;

pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const SERVER_NAME: &str = "pc-control-mcp";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn text(s: impl Into<String>) -> Value {
    json!({ "type": "text", "text": s.into() })
}

pub fn image(data_b64: impl Into<String>, mime: &str) -> Value {
    json!({ "type": "image", "data": data_b64.into(), "mimeType": mime })
}

pub fn result_ok(content: Vec<Value>) -> Value {
    json!({ "content": content, "isError": false })
}

pub fn result_err(msg: impl Into<String>) -> Value {
    json!({ "content": [ text(msg.into()) ], "isError": true })
}

pub fn rpc_result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
