//! Registre des outils MCP : definitions (tools/list) et dispatch (tools/call).
//! Detient le contexte partage (instance Enigo creee a la demande).

use crate::{keyboard, mcp, mouse, screen, system};
use enigo::{Enigo, Settings};
use serde_json::{json, Value};

/// Etat partage entre les appels d'outils.
pub struct Context {
    enigo: Option<Enigo>,
    overlay: Option<crate::overlay::OverlayHandle>,
}

impl Context {
    pub fn new(overlay: Option<crate::overlay::OverlayHandle>) -> Self {
        Context { enigo: None, overlay }
    }

    /// Declenche un flash de l'overlay (overlay actif uniquement).
    pub fn pulse(&self) {
        if let Some(o) = &self.overlay {
            o.pulse();
        }
    }

    /// Cree l'instance Enigo a la premiere utilisation (souris/clavier).
    /// Si l'init echoue, seuls les outils d'entree sont impactes, pas le serveur.
    pub fn enigo(&mut self) -> Result<&mut Enigo, String> {
        if self.enigo.is_none() {
            let e = Enigo::new(&Settings::default())
                .map_err(|e| format!("initialisation Enigo (souris/clavier) impossible: {e}"))?;
            self.enigo = Some(e);
        }
        Ok(self.enigo.as_mut().expect("enigo vient d'etre initialise"))
    }
}

// --- Helpers d'extraction d'arguments (utilises par tous les modules) ---

pub fn arg_i64(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(Value::as_i64)
}
pub fn arg_u64(args: &Value, key: &str) -> Option<u64> {
    args.get(key).and_then(Value::as_u64)
}
pub fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}
pub fn arg_bool(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

pub fn req_i64(args: &Value, key: &str) -> Result<i64, String> {
    arg_i64(args, key).ok_or_else(|| format!("parametre requis manquant ou invalide: '{key}' (entier)"))
}
pub fn req_u64(args: &Value, key: &str) -> Result<u64, String> {
    arg_u64(args, key).ok_or_else(|| format!("parametre requis manquant ou invalide: '{key}' (entier positif)"))
}
pub fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    arg_str(args, key).ok_or_else(|| format!("parametre requis manquant ou invalide: '{key}' (chaine)"))
}

/// Dispatch d'un appel d'outil. Convertit toute erreur en String pour le result MCP.
pub fn call(name: &str, args: &Value, ctx: &mut Context) -> Result<Vec<Value>, String> {
    // Controle suspendu par l'utilisateur (bouton Stopper de l'overlay) : on refuse
    // tout appel pendant la suspension, sans signaler d'activite a l'overlay.
    if crate::overlay::control_blocked() {
        return Err(format!(
            "controle suspendu par l'utilisateur via le bouton Stopper — reessaie dans {} s",
            crate::overlay::block_remaining_secs()
        ));
    }
    // Tout appel d'outil signale l'activite de l'IA : l'overlay s'allume.
    ctx.pulse();
    let result: mcp::ToolResult = (|| match name {
        // Souris
        "get_cursor_position" => mouse::get_cursor_position(ctx.enigo()?),
        "move_mouse" => mouse::move_mouse(ctx.enigo()?, args),
        "move_mouse_relative" => mouse::move_mouse_relative(ctx.enigo()?, args),
        "click" => mouse::click(ctx.enigo()?, args),
        "double_click" => mouse::multi_click(ctx.enigo()?, args, 2),
        "triple_click" => mouse::multi_click(ctx.enigo()?, args, 3),
        "mouse_down" => mouse::mouse_down(ctx.enigo()?, args),
        "mouse_up" => mouse::mouse_up(ctx.enigo()?, args),
        "drag_and_drop" => mouse::drag_and_drop(ctx.enigo()?, args),
        "scroll" => mouse::scroll(ctx.enigo()?, args),

        // Clavier
        "type_text" => keyboard::type_text(ctx.enigo()?, args),
        "key_press" => keyboard::key_press(ctx.enigo()?, args),
        "key_combo" => keyboard::key_combo(ctx.enigo()?, args),
        "key_down" => keyboard::key_down(ctx.enigo()?, args),
        "key_up" => keyboard::key_up(ctx.enigo()?, args),

        // Ecran
        "screenshot" => screen::screenshot(args),
        "screenshot_region" => screen::screenshot_region(args),
        "get_screen_size" => screen::get_screen_size(),
        "list_monitors" => screen::list_monitors(),
        "get_pixel_color" => screen::get_pixel_color(args),

        // Systeme
        "run_command" => system::run_command(args),
        "get_clipboard" => system::get_clipboard(),
        "set_clipboard" => system::set_clipboard(args),
        "list_windows" => system::list_windows(args),
        "focus_window" => system::focus_window(args),

        other => Err(format!("outil inconnu: '{other}'").into()),
    })();

    result.map_err(|e| e.to_string())
}

/// Schema JSON d'un objet sans aucun parametre.
fn no_params() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({ "name": name, "description": description, "inputSchema": input_schema })
}

/// Enumeration possible des boutons souris (reutilisee dans plusieurs schemas).
fn button_prop() -> Value {
    json!({ "type": "string", "enum": ["left", "right", "middle"], "default": "left", "description": "Bouton de la souris" })
}

/// Definitions exposees via tools/list.
pub fn list() -> Vec<Value> {
    vec![
        // ----- Souris -----
        tool(
            "get_cursor_position",
            "Retourne la position actuelle du curseur en pixels ecran (coordonnees globales).",
            no_params(),
        ),
        tool(
            "move_mouse",
            "Deplace le curseur a une position absolue (pixels ecran).",
            json!({
                "type": "object",
                "properties": {
                    "x": { "type": "integer", "description": "Coordonnee X absolue" },
                    "y": { "type": "integer", "description": "Coordonnee Y absolue" }
                },
                "required": ["x", "y"],
                "additionalProperties": false
            }),
        ),
        tool(
            "move_mouse_relative",
            "Deplace le curseur d'un decalage relatif a sa position actuelle.",
            json!({
                "type": "object",
                "properties": {
                    "dx": { "type": "integer", "description": "Decalage horizontal" },
                    "dy": { "type": "integer", "description": "Decalage vertical" }
                },
                "required": ["dx", "dy"],
                "additionalProperties": false
            }),
        ),
        tool(
            "click",
            "Clic simple. Deplace d'abord le curseur si x et y sont fournis.",
            json!({
                "type": "object",
                "properties": {
                    "button": button_prop(),
                    "x": { "type": "integer", "description": "Optionnel : X avant le clic" },
                    "y": { "type": "integer", "description": "Optionnel : Y avant le clic" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "double_click",
            "Double clic. Deplace d'abord le curseur si x et y sont fournis.",
            json!({
                "type": "object",
                "properties": {
                    "button": button_prop(),
                    "x": { "type": "integer" },
                    "y": { "type": "integer" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "triple_click",
            "Triple clic (selection de ligne/paragraphe). Deplace d'abord le curseur si x et y sont fournis.",
            json!({
                "type": "object",
                "properties": {
                    "button": button_prop(),
                    "x": { "type": "integer" },
                    "y": { "type": "integer" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "mouse_down",
            "Presse et maintient un bouton de souris (sans relacher).",
            json!({
                "type": "object",
                "properties": { "button": button_prop() },
                "additionalProperties": false
            }),
        ),
        tool(
            "mouse_up",
            "Relache un bouton de souris precedemment presse.",
            json!({
                "type": "object",
                "properties": { "button": button_prop() },
                "additionalProperties": false
            }),
        ),
        tool(
            "drag_and_drop",
            "Glisse-depose : presse au point source, deplace jusqu'a la destination, relache.",
            json!({
                "type": "object",
                "properties": {
                    "from_x": { "type": "integer" },
                    "from_y": { "type": "integer" },
                    "to_x": { "type": "integer" },
                    "to_y": { "type": "integer" },
                    "button": button_prop(),
                    "duration_ms": { "type": "integer", "default": 300, "description": "Duree du deplacement en ms" }
                },
                "required": ["from_x", "from_y", "to_x", "to_y"],
                "additionalProperties": false
            }),
        ),
        tool(
            "scroll",
            "Defilement molette en crans. dy positif = bas, dx positif = droite. Optionnellement positionne le pointeur avant.",
            json!({
                "type": "object",
                "properties": {
                    "dy": { "type": "integer", "default": 0, "description": "Crans verticaux (bas positif)" },
                    "dx": { "type": "integer", "default": 0, "description": "Crans horizontaux (droite positif)" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" }
                },
                "additionalProperties": false
            }),
        ),
        // ----- Clavier -----
        tool(
            "type_text",
            "Tape une chaine de texte Unicode (gere accents et symboles).",
            json!({
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Texte a taper" },
                    "delay_ms": { "type": "integer", "default": 0, "description": "Delai entre chaque caractere" }
                },
                "required": ["text"],
                "additionalProperties": false
            }),
        ),
        tool(
            "key_press",
            "Appuie puis relache une touche. Noms: enter, esc, tab, space, backspace, delete, up, down, left, right, home, end, pageup, pagedown, f1..f24, ctrl, alt, shift, win, ou un caractere (ex 'a').",
            json!({
                "type": "object",
                "properties": { "key": { "type": "string", "description": "Nom de la touche" } },
                "required": ["key"],
                "additionalProperties": false
            }),
        ),
        tool(
            "key_combo",
            "Raccourci clavier : presse les modificateurs puis la touche, relache en sens inverse. Ex: 'ctrl+c', 'ctrl+shift+s', 'alt+f4'.",
            json!({
                "type": "object",
                "properties": {
                    "combo": { "type": "string", "description": "Combinaison separee par '+', ex 'ctrl+shift+esc'" },
                    "keys": { "type": "array", "items": { "type": "string" }, "description": "Alternative : liste de touches" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "key_down",
            "Presse et maintient une touche (sans relacher).",
            json!({
                "type": "object",
                "properties": { "key": { "type": "string" } },
                "required": ["key"],
                "additionalProperties": false
            }),
        ),
        tool(
            "key_up",
            "Relache une touche precedemment maintenue.",
            json!({
                "type": "object",
                "properties": { "key": { "type": "string" } },
                "required": ["key"],
                "additionalProperties": false
            }),
        ),
        // ----- Ecran -----
        tool(
            "screenshot",
            "Capture un moniteur entier et retourne l'image (PNG ou JPEG) en base64.",
            json!({
                "type": "object",
                "properties": {
                    "monitor_index": { "type": "integer", "description": "Index du moniteur (defaut : principal)" },
                    "format": { "type": "string", "enum": ["png", "jpeg"], "default": "png" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "screenshot_region",
            "Capture une zone rectangulaire de l'ecran (coordonnees ecran globales) et retourne l'image base64.",
            json!({
                "type": "object",
                "properties": {
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer", "minimum": 1 },
                    "height": { "type": "integer", "minimum": 1 },
                    "format": { "type": "string", "enum": ["png", "jpeg"], "default": "png" }
                },
                "required": ["x", "y", "width", "height"],
                "additionalProperties": false
            }),
        ),
        tool(
            "get_screen_size",
            "Retourne la taille du bureau virtuel (tous moniteurs) et celle du moniteur principal.",
            no_params(),
        ),
        tool(
            "list_monitors",
            "Liste tous les moniteurs (index, position, taille, scale, primaire).",
            no_params(),
        ),
        tool(
            "get_pixel_color",
            "Retourne la couleur du pixel a une position ecran (RGB + hex).",
            json!({
                "type": "object",
                "properties": {
                    "x": { "type": "integer" },
                    "y": { "type": "integer" }
                },
                "required": ["x", "y"],
                "additionalProperties": false
            }),
        ),
        // ----- Systeme -----
        tool(
            "run_command",
            "Execute une commande shell Windows et retourne stdout, stderr et le code de sortie.",
            json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Commande a executer" },
                    "shell": { "type": "string", "enum": ["powershell", "cmd"], "default": "powershell" },
                    "cwd": { "type": "string", "description": "Repertoire de travail optionnel" },
                    "timeout_ms": { "type": "integer", "default": 60000, "description": "Timeout en ms (defaut 60s)" }
                },
                "required": ["command"],
                "additionalProperties": false
            }),
        ),
        tool(
            "get_clipboard",
            "Lit le texte actuel du presse-papiers.",
            no_params(),
        ),
        tool(
            "set_clipboard",
            "Ecrit du texte dans le presse-papiers.",
            json!({
                "type": "object",
                "properties": { "text": { "type": "string" } },
                "required": ["text"],
                "additionalProperties": false
            }),
        ),
        tool(
            "list_windows",
            "Liste les fenetres visibles (handle, titre, PID, position, taille, minimisee).",
            json!({
                "type": "object",
                "properties": {
                    "visible_only": { "type": "boolean", "default": true },
                    "title_contains": { "type": "string", "description": "Filtre optionnel sur le titre (sous-chaine, insensible a la casse)" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "focus_window",
            "Met une fenetre au premier plan (par handle hwnd, ou par sous-chaine de titre).",
            json!({
                "type": "object",
                "properties": {
                    "hwnd": { "type": "integer", "description": "Handle de la fenetre" },
                    "title": { "type": "string", "description": "Sous-chaine du titre (insensible a la casse)" }
                },
                "additionalProperties": false
            }),
        ),
    ]
}
