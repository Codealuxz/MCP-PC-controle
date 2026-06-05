//! Operations souris via enigo : position, deplacement, clics, drag & drop, scroll.

use crate::mcp::{self, ToolResult};
use crate::tools::{arg_i64, arg_str, req_i64};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Mouse};
use serde_json::{json, Value};
use std::thread::sleep;
use std::time::Duration;

fn parse_button(args: &Value) -> Button {
    match arg_str(args, "button").unwrap_or("left").to_lowercase().as_str() {
        "right" => Button::Right,
        "middle" => Button::Middle,
        _ => Button::Left,
    }
}

/// Mouvement smooth desactivable via PC_CONTROL_SMOOTH=0.
fn smooth_enabled() -> bool {
    !matches!(
        std::env::var("PC_CONTROL_SMOOTH").ok().as_deref(),
        Some("0") | Some("false") | Some("False")
    )
}

/// Deplace le curseur en douceur (interpolation + easing) de sa position
/// actuelle vers (x, y) : mouvement "humain" et lisible a l'ecran.
pub fn smooth_move_to(enigo: &mut Enigo, x: i32, y: i32) -> Result<(), Box<dyn std::error::Error>> {
    let (sx, sy) = enigo.location().unwrap_or((x, y));
    let dx = (x - sx) as f32;
    let dy = (y - sy) as f32;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 2.0 {
        enigo.move_mouse(x, y, Coordinate::Abs)?;
        return Ok(());
    }
    // Pas proportionnels a la distance, bornes pour rester fluide sans trainer.
    let steps = ((dist / 12.0).round() as i32).clamp(6, 40);
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let e = t * t * (3.0 - 2.0 * t); // smoothstep (ease-in-out)
        let cx = sx + (dx * e).round() as i32;
        let cy = sy + (dy * e).round() as i32;
        enigo.move_mouse(cx, cy, Coordinate::Abs)?;
        sleep(Duration::from_millis(7));
    }
    enigo.move_mouse(x, y, Coordinate::Abs)?; // position finale exacte
    Ok(())
}

/// Deplace vers (x, y) : smooth par defaut, instantane si desactive.
pub fn move_to(enigo: &mut Enigo, x: i32, y: i32) -> Result<(), Box<dyn std::error::Error>> {
    if smooth_enabled() {
        smooth_move_to(enigo, x, y)
    } else {
        enigo.move_mouse(x, y, Coordinate::Abs)?;
        Ok(())
    }
}

/// Deplace le curseur (smooth) si x ET y sont presents dans les arguments.
fn move_if_xy(enigo: &mut Enigo, args: &Value) -> Result<(), Box<dyn std::error::Error>> {
    if let (Some(x), Some(y)) = (arg_i64(args, "x"), arg_i64(args, "y")) {
        move_to(enigo, x as i32, y as i32)?;
    }
    Ok(())
}

pub fn get_cursor_position(enigo: &mut Enigo) -> ToolResult {
    let (x, y) = enigo.location()?;
    Ok(vec![mcp::text(json!({ "x": x, "y": y }).to_string())])
}

pub fn move_mouse(enigo: &mut Enigo, args: &Value) -> ToolResult {
    let x = req_i64(args, "x")? as i32;
    let y = req_i64(args, "y")? as i32;
    move_to(enigo, x, y)?;
    Ok(vec![mcp::text(format!("curseur deplace en ({x}, {y})"))])
}

pub fn move_mouse_relative(enigo: &mut Enigo, args: &Value) -> ToolResult {
    let dx = req_i64(args, "dx")? as i32;
    let dy = req_i64(args, "dy")? as i32;
    let (sx, sy) = enigo.location().unwrap_or((0, 0));
    move_to(enigo, sx + dx, sy + dy)?;
    let (x, y) = enigo.location()?;
    Ok(vec![mcp::text(format!("curseur deplace de ({dx}, {dy}) -> ({x}, {y})"))])
}

pub fn click(enigo: &mut Enigo, args: &Value) -> ToolResult {
    move_if_xy(enigo, args)?;
    let button = parse_button(args);
    enigo.button(button, Direction::Click)?;
    Ok(vec![mcp::text(format!("clic {button:?}"))])
}

/// Double/triple clic : enchaine `count` clics rapproches.
pub fn multi_click(enigo: &mut Enigo, args: &Value, count: u32) -> ToolResult {
    move_if_xy(enigo, args)?;
    let button = parse_button(args);
    for _ in 0..count {
        enigo.button(button, Direction::Click)?;
        sleep(Duration::from_millis(40));
    }
    Ok(vec![mcp::text(format!("{count} clics {button:?}"))])
}

pub fn mouse_down(enigo: &mut Enigo, args: &Value) -> ToolResult {
    let button = parse_button(args);
    enigo.button(button, Direction::Press)?;
    Ok(vec![mcp::text(format!("bouton {button:?} enfonce"))])
}

pub fn mouse_up(enigo: &mut Enigo, args: &Value) -> ToolResult {
    let button = parse_button(args);
    enigo.button(button, Direction::Release)?;
    Ok(vec![mcp::text(format!("bouton {button:?} relache"))])
}

pub fn drag_and_drop(enigo: &mut Enigo, args: &Value) -> ToolResult {
    let from_x = req_i64(args, "from_x")? as i32;
    let from_y = req_i64(args, "from_y")? as i32;
    let to_x = req_i64(args, "to_x")? as i32;
    let to_y = req_i64(args, "to_y")? as i32;
    let button = parse_button(args);
    let duration_ms = arg_i64(args, "duration_ms").unwrap_or(300).max(0) as u64;

    // 1. point de depart, 2. presser, 3. deplacer en interpolant, 4. relacher.
    enigo.move_mouse(from_x, from_y, Coordinate::Abs)?;
    sleep(Duration::from_millis(60));
    enigo.button(button, Direction::Press)?;
    sleep(Duration::from_millis(60));

    let steps: i32 = 25;
    let step_delay = Duration::from_millis((duration_ms / steps as u64).max(1));
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let x = from_x + ((to_x - from_x) as f32 * t).round() as i32;
        let y = from_y + ((to_y - from_y) as f32 * t).round() as i32;
        enigo.move_mouse(x, y, Coordinate::Abs)?;
        sleep(step_delay);
    }
    sleep(Duration::from_millis(60));
    enigo.button(button, Direction::Release)?;

    Ok(vec![mcp::text(format!(
        "glisse-depose {button:?} de ({from_x}, {from_y}) vers ({to_x}, {to_y})"
    ))])
}

pub fn scroll(enigo: &mut Enigo, args: &Value) -> ToolResult {
    move_if_xy(enigo, args)?;
    let dy = arg_i64(args, "dy").unwrap_or(0) as i32;
    let dx = arg_i64(args, "dx").unwrap_or(0) as i32;
    if dy != 0 {
        enigo.scroll(dy, Axis::Vertical)?;
    }
    if dx != 0 {
        enigo.scroll(dx, Axis::Horizontal)?;
    }
    Ok(vec![mcp::text(format!("scroll dx={dx} dy={dy}"))])
}
