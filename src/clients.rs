//! Detection et configuration des clients IA (Claude Code, Codex, Gemini, OpenCode).
//! Permet de savoir si le serveur MCP est enregistre et de l'ajouter/retirer
//! dans le fichier de config de chaque client, sans jamais ecraser de donnees.

use serde_json::{json, Value};
use std::error::Error;
use std::fs;
use std::path::PathBuf;

/// Cle d'enregistrement du serveur dans les configs.
const SERVER_KEY: &str = "pc-control-mcp";

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// JSON avec cle "mcpServers" (Claude Code, Gemini CLI).
    McpServersJson,
    /// JSON avec cle "mcp" et entree { type:"local", command:[...] } (OpenCode).
    OpencodeJson,
    /// TOML avec table [mcp_servers.<nom>] (Codex CLI).
    CodexToml,
}

pub struct Client {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    pub path: PathBuf,
}

pub struct Status {
    pub id: String,
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub registered: bool,
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| ".".to_string()))
}

/// Chemin absolu de l'executable courant, reference dans les configs.
pub fn exe_path() -> String {
    std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "pc-control-mcp.exe".to_string())
}

pub fn all() -> Vec<Client> {
    let h = home();
    vec![
        Client {
            id: "claude",
            name: "Claude Code",
            kind: Kind::McpServersJson,
            path: h.join(".claude.json"),
        },
        Client {
            id: "codex",
            name: "OpenAI Codex CLI",
            kind: Kind::CodexToml,
            path: h.join(".codex").join("config.toml"),
        },
        Client {
            id: "gemini",
            name: "Gemini CLI",
            kind: Kind::McpServersJson,
            path: h.join(".gemini").join("settings.json"),
        },
        Client {
            id: "opencode",
            name: "OpenCode",
            kind: Kind::OpencodeJson,
            path: h.join(".config").join("opencode").join("opencode.json"),
        },
    ]
}

pub fn find(id: &str) -> Option<Client> {
    all().into_iter().find(|c| c.id == id)
}

fn json_key(kind: Kind) -> &'static str {
    match kind {
        Kind::OpencodeJson => "mcp",
        _ => "mcpServers",
    }
}

/// Entree JSON du serveur selon le client.
fn json_entry(kind: Kind, exe: &str) -> Value {
    match kind {
        Kind::OpencodeJson => json!({
            "type": "local",
            "command": [exe, "serve"],
            "enabled": true
        }),
        // Claude Code / Gemini : stdio command + args
        _ => json!({
            "type": "stdio",
            "command": exe,
            "args": ["serve"]
        }),
    }
}

pub fn status(c: &Client) -> Status {
    Status {
        id: c.id.to_string(),
        name: c.name.to_string(),
        path: c.path.display().to_string(),
        exists: c.path.exists(),
        registered: is_registered(c).unwrap_or(false),
    }
}

fn is_registered(c: &Client) -> Result<bool, Box<dyn Error>> {
    if !c.path.exists() {
        return Ok(false);
    }
    let text = fs::read_to_string(&c.path)?;
    match c.kind {
        Kind::CodexToml => Ok(text.contains(&format!("[mcp_servers.{SERVER_KEY}]"))),
        _ => {
            let v: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({}));
            let key = json_key(c.kind);
            Ok(v.get(key).and_then(|m| m.get(SERVER_KEY)).is_some())
        }
    }
}

/// Sauvegarde une copie .bak avant toute modification d'un fichier existant.
fn backup(path: &PathBuf) {
    if path.exists() {
        let bak = path.with_extension(format!(
            "{}.bak",
            path.extension().and_then(|e| e.to_str()).unwrap_or("")
        ));
        let _ = fs::copy(path, bak);
    }
}

pub fn add(c: &Client, exe: &str) -> Result<(), Box<dyn Error>> {
    if let Some(parent) = c.path.parent() {
        fs::create_dir_all(parent)?;
    }
    backup(&c.path);

    match c.kind {
        Kind::CodexToml => add_toml(c, exe),
        _ => {
            let mut v = read_json_safe(c)?;
            let key = json_key(c.kind);
            let obj = v.as_object_mut().ok_or("config JSON racine invalide")?;
            let map = obj
                .entry(key.to_string())
                .or_insert_with(|| json!({}));
            if !map.is_object() {
                *map = json!({});
            }
            map.as_object_mut()
                .ok_or("section mcpServers invalide")?
                .insert(SERVER_KEY.to_string(), json_entry(c.kind, exe));
            fs::write(&c.path, serde_json::to_string_pretty(&v)?)?;
            Ok(())
        }
    }
}

pub fn remove(c: &Client) -> Result<(), Box<dyn Error>> {
    if !c.path.exists() {
        return Ok(());
    }
    backup(&c.path);

    match c.kind {
        Kind::CodexToml => {
            let text = fs::read_to_string(&c.path)?;
            let header = format!("[mcp_servers.{SERVER_KEY}]");
            fs::write(&c.path, strip_toml_block(&text, &header))?;
            Ok(())
        }
        _ => {
            let mut v = read_json_safe(c)?;
            let key = json_key(c.kind);
            if let Some(map) = v.get_mut(key).and_then(|m| m.as_object_mut()) {
                map.remove(SERVER_KEY);
            }
            fs::write(&c.path, serde_json::to_string_pretty(&v)?)?;
            Ok(())
        }
    }
}

/// Lit un JSON existant SANS jamais detruire son contenu : si le fichier existe
/// mais est illisible, on remonte une erreur plutot que d'ecraser.
fn read_json_safe(c: &Client) -> Result<Value, Box<dyn Error>> {
    if !c.path.exists() {
        return Ok(json!({}));
    }
    let text = fs::read_to_string(&c.path)?;
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| format!("config existante illisible ({}): {e}", c.path.display()))?;
    if !v.is_object() {
        return Err(format!("config racine non-objet ({})", c.path.display()).into());
    }
    Ok(v)
}

fn add_toml(c: &Client, exe: &str) -> Result<(), Box<dyn Error>> {
    let header = format!("[mcp_servers.{SERVER_KEY}]");
    // Chaine TOML litterale (guillemets simples) : pas d'echappement des backslashes.
    let block = format!("\n{header}\ncommand = '{exe}'\nargs = [\"serve\"]\n");

    let mut text = if c.path.exists() {
        fs::read_to_string(&c.path)?
    } else {
        String::new()
    };

    if text.contains(&header) {
        text = strip_toml_block(&text, &header);
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&block);
    fs::write(&c.path, text)?;
    Ok(())
}

/// Retire un bloc de table TOML (du header jusqu'a la prochaine table ou EOF).
fn strip_toml_block(text: &str, header: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in text.lines() {
        let t = line.trim();
        if t == header {
            skipping = true;
            continue;
        }
        if skipping {
            if t.starts_with('[') {
                skipping = false; // nouvelle table : on la conserve
            } else {
                continue; // toujours dans le bloc a retirer
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}
