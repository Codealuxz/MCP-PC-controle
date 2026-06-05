//! Operations clavier via enigo : frappe de texte, touches, combinaisons.

use crate::mcp::{self, ToolResult};
use crate::tools::{arg_i64, arg_str, req_str};
use enigo::{Direction, Enigo, Key, Keyboard};
use serde_json::Value;
use std::thread::sleep;
use std::time::Duration;

/// Convertit un nom de touche en `enigo::Key`. Un nom d'un seul caractere
/// devient `Key::Unicode(c)`. Insensible a la casse pour les noms speciaux.
pub fn parse_key(name: &str) -> Result<Key, String> {
    let raw = name.trim();
    let lower = raw.to_lowercase();
    let key = match lower.as_str() {
        "enter" | "return" => Key::Return,
        "tab" => Key::Tab,
        "esc" | "escape" => Key::Escape,
        "space" | "spacebar" | " " => Key::Space,
        "backspace" | "back" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" | "ins" => Key::Insert,
        "up" | "uparrow" | "arrowup" => Key::UpArrow,
        "down" | "downarrow" | "arrowdown" => Key::DownArrow,
        "left" | "leftarrow" | "arrowleft" => Key::LeftArrow,
        "right" | "rightarrow" | "arrowright" => Key::RightArrow,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "ctrl" | "control" => Key::Control,
        "alt" | "menu" => Key::Alt,
        "shift" => Key::Shift,
        "win" | "super" | "meta" | "cmd" | "command" => Key::Meta,
        "capslock" | "caps" => Key::CapsLock,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        "f13" => Key::F13,
        "f14" => Key::F14,
        "f15" => Key::F15,
        "f16" => Key::F16,
        "f17" => Key::F17,
        "f18" => Key::F18,
        "f19" => Key::F19,
        "f20" => Key::F20,
        _ => {
            // Un seul caractere Unicode -> touche correspondante (on garde la casse d'origine).
            let mut chars = raw.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Key::Unicode(c),
                _ => return Err(format!("touche inconnue: '{name}'")),
            }
        }
    };
    Ok(key)
}

pub fn type_text(enigo: &mut Enigo, args: &Value) -> ToolResult {
    let text = req_str(args, "text")?;
    let delay = arg_i64(args, "delay_ms").unwrap_or(0).max(0) as u64;

    if delay == 0 {
        enigo.text(text)?;
    } else {
        // Frappe caractere par caractere avec un delai (apparence plus humaine).
        for c in text.chars() {
            enigo.text(&c.to_string())?;
            sleep(Duration::from_millis(delay));
        }
    }
    Ok(vec![mcp::text(format!("texte tape ({} caracteres)", text.chars().count()))])
}

pub fn key_press(enigo: &mut Enigo, args: &Value) -> ToolResult {
    let name = req_str(args, "key")?;
    let key = parse_key(name)?;
    enigo.key(key, Direction::Click)?;
    Ok(vec![mcp::text(format!("touche '{name}' appuyee"))])
}

pub fn key_down(enigo: &mut Enigo, args: &Value) -> ToolResult {
    let name = req_str(args, "key")?;
    let key = parse_key(name)?;
    enigo.key(key, Direction::Press)?;
    Ok(vec![mcp::text(format!("touche '{name}' maintenue"))])
}

pub fn key_up(enigo: &mut Enigo, args: &Value) -> ToolResult {
    let name = req_str(args, "key")?;
    let key = parse_key(name)?;
    enigo.key(key, Direction::Release)?;
    Ok(vec![mcp::text(format!("touche '{name}' relachee"))])
}

pub fn key_combo(enigo: &mut Enigo, args: &Value) -> ToolResult {
    // Source du combo : champ "combo" (ex "ctrl+shift+s") ou tableau "keys".
    let combo: String = if let Some(s) = arg_str(args, "combo") {
        s.to_string()
    } else if let Some(arr) = args.get("keys").and_then(Value::as_array) {
        arr.iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("+")
    } else {
        return Err("'combo' (chaine) ou 'keys' (tableau) requis".into());
    };

    let parts: Vec<&str> = combo
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return Err("combinaison vide".into());
    }

    let (last, mods) = parts.split_last().expect("parts non vide");

    // Presser les modificateurs dans l'ordre, cliquer la touche finale,
    // relacher les modificateurs en sens inverse.
    for m in mods {
        enigo.key(parse_key(m)?, Direction::Press)?;
    }
    enigo.key(parse_key(last)?, Direction::Click)?;
    for m in mods.iter().rev() {
        enigo.key(parse_key(m)?, Direction::Release)?;
    }

    Ok(vec![mcp::text(format!("combinaison '{combo}' executee"))])
}
