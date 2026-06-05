//! pc-control-mcp — serveur MCP (stdio) donnant a un agent IA le controle complet
//! du PC : souris, clavier, capture d'ecran, presse-papiers, commandes Windows.
//!
//! Transport : JSON-RPC 2.0, un message JSON par ligne sur stdin/stdout.
//! IMPORTANT : stdout est reserve au protocole. Tous les logs vont sur stderr.

mod clients;
mod keyboard;
mod mcp;
mod mouse;
mod overlay;
mod screen;
mod system;
mod tools;
mod ui;

use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

/// Log sur stderr uniquement (stdout est reserve au protocole MCP).
pub fn log(msg: &str) {
    eprintln!("[pc-control-mcp] {msg}");
}

fn main() {
    // Routage par argument :
    //   (aucun) / ui  -> interface de configuration (lance par un humain)
    //   serve         -> serveur MCP stdio (lance par le client IA)
    let arg = std::env::args().nth(1).unwrap_or_default();
    match arg.as_str() {
        "serve" | "server" | "mcp" | "stdio" => run_server(),
        "" | "ui" | "gui" | "config" => {
            if let Err(e) = ui::run() {
                log(&format!("erreur interface: {e}"));
                std::process::exit(1);
            }
        }
        "-h" | "--help" | "help" => print_help(),
        other => {
            eprintln!("Argument inconnu: '{other}'\n");
            print_help();
        }
    }
}

fn print_help() {
    eprintln!(
        "pc-control-mcp — controle complet du PC pour agents IA (serveur MCP)\n\n\
         USAGE:\n  \
         pc-control-mcp            Ouvre l'interface de configuration (navigateur)\n  \
         pc-control-mcp serve      Lance le serveur MCP en stdio (pour le client IA)\n  \
         pc-control-mcp --help     Affiche cette aide\n"
    );
}

fn run_server() {
    log(&format!(
        "demarrage v{} — protocole MCP {}",
        mcp::SERVER_VERSION,
        mcp::PROTOCOL_VERSION
    ));

    // Overlay visuel "l'IA controle le PC" (halo + couronne curseur).
    let overlay = overlay::spawn();
    if overlay.is_some() {
        log("overlay visuel actif (PC_CONTROL_OVERLAY=0 pour desactiver)");
    }

    let stdin = io::stdin();
    let mut stdout = io::stdout();
    let mut ctx = tools::Context::new(overlay);

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                log(&format!("erreur lecture stdin: {e}"));
                break;
            }
        };
        // On retire un eventuel BOM UTF-8 en tete (certains clients/shells en
        // ajoutent un en debut de flux) avant de parser.
        let line = line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            continue;
        }

        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                log(&format!("JSON-RPC invalide ignore: {e}"));
                continue;
            }
        };

        if let Some(resp) = handle(&msg, &mut ctx) {
            let out = resp.to_string();
            if writeln!(stdout, "{out}").is_err() {
                break;
            }
            let _ = stdout.flush();
        }
    }

    log("arret du serveur");
}

/// Route un message JSON-RPC. Retourne Some(reponse) pour une requete,
/// None pour une notification (pas de reponse attendue).
fn handle(msg: &Value, ctx: &mut tools::Context) -> Option<Value> {
    let method = msg.get("method").and_then(Value::as_str)?;
    let id = msg.get("id").cloned();

    match method {
        "initialize" => {
            let id = id?;
            // On renvoie la version de protocole demandee par le client si presente
            // (compatibilite maximale avec Claude Code, Codex, Gemini CLI, OpenCode).
            let requested = msg
                .get("params")
                .and_then(|p| p.get("protocolVersion"))
                .and_then(Value::as_str)
                .unwrap_or(mcp::PROTOCOL_VERSION)
                .to_string();

            let result = json!({
                "protocolVersion": requested,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": mcp::SERVER_NAME, "version": mcp::SERVER_VERSION }
            });
            Some(mcp::rpc_result(&id, result))
        }

        // Notifications : pas de reponse.
        "notifications/initialized" | "initialized" | "notifications/cancelled" => None,

        "ping" => {
            let id = id?;
            Some(mcp::rpc_result(&id, json!({})))
        }

        "tools/list" => {
            let id = id?;
            Some(mcp::rpc_result(&id, json!({ "tools": tools::list() })))
        }

        "tools/call" => {
            let id = id?;
            let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));

            log(&format!("tools/call: {name}"));
            let result = match tools::call(name, &args, ctx) {
                Ok(content) => mcp::result_ok(content),
                Err(e) => mcp::result_err(e),
            };
            Some(mcp::rpc_result(&id, result))
        }

        other => {
            // Requete (avec id) vers une methode inconnue : erreur JSON-RPC.
            // Notification inconnue : on ignore.
            id.map(|id| mcp::rpc_error(&id, -32601, &format!("methode inconnue: {other}")))
        }
    }
}
