//! Interface web locale de configuration : enregistre/retire le serveur MCP dans
//! les fichiers de config des clients IA (Claude Code, Codex, Gemini, OpenCode).

use crate::clients;
use serde_json::{json, Value};
use std::io::Cursor;
use tiny_http::{Header, Method, Request, Response, Server};

const INDEX_HTML: &str = include_str!("ui.html");
const ADDR: &str = "127.0.0.1:7333";

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let server = Server::http(ADDR).map_err(|e| format!("demarrage du serveur HTTP impossible: {e}"))?;
    let url = format!("http://{ADDR}/");
    eprintln!("[pc-control-mcp] interface de configuration ouverte : {url}");
    open_browser(&url);

    for mut request in server.incoming_requests() {
        let method = request.method().clone();
        let path = request.url().split('?').next().unwrap_or("").to_string();
        let response = route(&method, &path, &mut request);
        let _ = request.respond(response);
    }
    Ok(())
}

fn route(method: &Method, path: &str, request: &mut Request) -> Response<Cursor<Vec<u8>>> {
    match (method, path) {
        (&Method::Get, "/") => html(INDEX_HTML),
        (&Method::Get, "/api/status") => json_resp(&status_json()),
        (&Method::Post, "/api/add") => act(&read_body(request), true),
        (&Method::Post, "/api/remove") => act(&read_body(request), false),
        _ => Response::from_string("Not Found").with_status_code(404),
    }
}

fn status_json() -> Value {
    let arr: Vec<Value> = clients::all()
        .iter()
        .map(|c| {
            let s = clients::status(c);
            json!({
                "id": s.id,
                "name": s.name,
                "path": s.path,
                "exists": s.exists,
                "registered": s.registered
            })
        })
        .collect();
    json!({ "exe": clients::exe_path(), "clients": arr })
}

fn act(body: &Value, add: bool) -> Response<Cursor<Vec<u8>>> {
    let ids: Vec<String> = body
        .get("clients")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();

    let exe = clients::exe_path();
    let mut results = Vec::new();
    for id in &ids {
        match clients::find(id) {
            Some(c) => {
                let r = if add { clients::add(&c, &exe) } else { clients::remove(&c) };
                results.push(json!({
                    "id": id,
                    "ok": r.is_ok(),
                    "error": r.as_ref().err().map(|e| e.to_string())
                }));
            }
            None => results.push(json!({ "id": id, "ok": false, "error": "client inconnu" })),
        }
    }

    json_resp(&json!({ "results": results, "status": status_json() }))
}

fn read_body(request: &mut Request) -> Value {
    let mut s = String::new();
    let _ = request.as_reader().read_to_string(&mut s);
    serde_json::from_str(&s).unwrap_or_else(|_| json!({}))
}

fn json_resp(v: &Value) -> Response<Cursor<Vec<u8>>> {
    let header =
        Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]).unwrap();
    Response::from_data(v.to_string().into_bytes()).with_header(header)
}

fn html(body: &str) -> Response<Cursor<Vec<u8>>> {
    let header = Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..]).unwrap();
    Response::from_data(body.as_bytes().to_vec()).with_header(header)
}

fn open_browser(url: &str) {
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
}
