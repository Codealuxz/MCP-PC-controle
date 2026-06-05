//! Couche protocole MCP (Model Context Protocol) — JSON-RPC 2.0 sur stdio.
//! Construit les blocs de contenu et les enveloppes de reponse. Aucune dependance
//! a part serde_json : tout le reste du serveur s'appuie sur ces helpers.

use serde_json::{json, Value};

/// Resultat d'un handler d'outil : une liste de blocs de contenu, ou une erreur.
/// On utilise Box<dyn Error> pour propager n'importe quelle erreur (enigo, xcap,
/// io, image, arboard...) avec `?`. La frontiere de dispatch la convertit en String.
pub type ToolResult = Result<Vec<Value>, Box<dyn std::error::Error>>;

pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const SERVER_NAME: &str = "pc-control-mcp";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Bloc de contenu texte.
pub fn text(s: impl Into<String>) -> Value {
    json!({ "type": "text", "text": s.into() })
}

/// Bloc de contenu image (data encodee en base64 + mimeType, ex "image/png").
pub fn image(data_b64: impl Into<String>, mime: &str) -> Value {
    json!({ "type": "image", "data": data_b64.into(), "mimeType": mime })
}

/// Resultat d'un tools/call reussi.
pub fn result_ok(content: Vec<Value>) -> Value {
    json!({ "content": content, "isError": false })
}

/// Resultat d'un tools/call en erreur applicative (l'agent voit le message,
/// ce n'est pas une erreur de protocole JSON-RPC).
pub fn result_err(msg: impl Into<String>) -> Value {
    json!({ "content": [ text(msg.into()) ], "isError": true })
}

/// Reponse JSON-RPC de succes.
pub fn rpc_result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// Reponse JSON-RPC d'erreur protocole (codes JSON-RPC standard).
pub fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
