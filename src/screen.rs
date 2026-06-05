//! Capture d'ecran et inspection via xcap : screenshot, region, taille, moniteurs, pixel.

use crate::mcp::{self, ToolResult};
use crate::tools::{arg_str, arg_u64, req_i64, req_u64};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use std::io::Cursor;
use xcap::image::{ImageFormat, RgbaImage};
use xcap::Monitor;

/// Encode un RgbaImage en PNG ou JPEG, retourne (base64, mimeType).
fn encode(img: &RgbaImage, format: &str) -> Result<(String, &'static str), Box<dyn std::error::Error>> {
    let mut buf: Vec<u8> = Vec::new();
    if format == "jpeg" {
        // Le JPEG ne supporte pas l'alpha : on convertit en RGB8.
        let rgb = xcap::image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
        rgb.write_to(&mut Cursor::new(&mut buf), ImageFormat::Jpeg)?;
        Ok((STANDARD.encode(&buf), "image/jpeg"))
    } else {
        img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)?;
        Ok((STANDARD.encode(&buf), "image/png"))
    }
}

/// Retourne le moniteur principal (ou le premier disponible).
fn primary_monitor() -> Result<Monitor, Box<dyn std::error::Error>> {
    let monitors = Monitor::all()?;
    monitors
        .into_iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| Monitor::all().ok().and_then(|mut v| v.drain(..).next()))
        .ok_or_else(|| "aucun moniteur detecte".into())
}

pub fn screenshot(args: &Value) -> ToolResult {
    let format = arg_str(args, "format").unwrap_or("png");
    let monitors = Monitor::all()?;

    let monitor = match arg_u64(args, "monitor_index") {
        Some(i) => monitors
            .into_iter()
            .nth(i as usize)
            .ok_or_else(|| format!("moniteur d'index {i} introuvable"))?,
        None => primary_monitor()?,
    };

    let img = monitor.capture_image()?;
    let (w, h) = (img.width(), img.height());
    let (b64, mime) = encode(&img, format)?;

    Ok(vec![
        mcp::text(format!("capture {w}x{h} (moniteur '{}')", monitor.name().unwrap_or_default())),
        mcp::image(b64, mime),
    ])
}

pub fn screenshot_region(args: &Value) -> ToolResult {
    let x = req_i64(args, "x")?;
    let y = req_i64(args, "y")?;
    let width = req_u64(args, "width")? as u32;
    let height = req_u64(args, "height")? as u32;
    let format = arg_str(args, "format").unwrap_or("png");

    // Trouver le moniteur sous le point (coordonnees ecran globales),
    // puis convertir en coordonnees relatives a ce moniteur.
    let monitor = Monitor::from_point(x as i32, y as i32)?;
    let mx = monitor.x()? as i64;
    let my = monitor.y()? as i64;
    let rel_x = (x - mx).max(0) as u32;
    let rel_y = (y - my).max(0) as u32;

    let img = monitor.capture_region(rel_x, rel_y, width, height)?;
    let (w, h) = (img.width(), img.height());
    let (b64, mime) = encode(&img, format)?;

    Ok(vec![
        mcp::text(format!("capture region {w}x{h} a ({x}, {y})")),
        mcp::image(b64, mime),
    ])
}

pub fn get_screen_size() -> ToolResult {
    let monitors = Monitor::all()?;
    let (mut min_x, mut min_y) = (i32::MAX, i32::MAX);
    let (mut max_x, mut max_y) = (i32::MIN, i32::MIN);
    let (mut pw, mut ph) = (0u32, 0u32);

    for m in &monitors {
        let x = m.x()?;
        let y = m.y()?;
        let w = m.width()? as i32;
        let h = m.height()? as i32;
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x + w);
        max_y = max_y.max(y + h);
        if m.is_primary().unwrap_or(false) {
            pw = m.width()?;
            ph = m.height()?;
        }
    }

    let (vw, vh) = if monitors.is_empty() {
        (0, 0)
    } else {
        ((max_x - min_x) as u32, (max_y - min_y) as u32)
    };

    Ok(vec![mcp::text(
        json!({
            "width": vw,
            "height": vh,
            "primary_width": pw,
            "primary_height": ph,
            "monitor_count": monitors.len()
        })
        .to_string(),
    )])
}

pub fn list_monitors() -> ToolResult {
    let monitors = Monitor::all()?;
    let mut out = Vec::with_capacity(monitors.len());
    for (i, m) in monitors.iter().enumerate() {
        out.push(json!({
            "index": i,
            "name": m.name().unwrap_or_default(),
            "x": m.x().unwrap_or(0),
            "y": m.y().unwrap_or(0),
            "width": m.width().unwrap_or(0),
            "height": m.height().unwrap_or(0),
            "scale": m.scale_factor().unwrap_or(1.0),
            "is_primary": m.is_primary().unwrap_or(false)
        }));
    }
    Ok(vec![mcp::text(Value::Array(out).to_string())])
}

pub fn get_pixel_color(args: &Value) -> ToolResult {
    let x = req_i64(args, "x")?;
    let y = req_i64(args, "y")?;

    let monitor = Monitor::from_point(x as i32, y as i32)?;
    let mx = monitor.x()? as i64;
    let my = monitor.y()? as i64;
    let img = monitor.capture_image()?;

    let px_x = (x - mx).max(0) as u32;
    let px_y = (y - my).max(0) as u32;
    if px_x >= img.width() || px_y >= img.height() {
        return Err(format!("coordonnees ({x}, {y}) hors du moniteur").into());
    }

    let p = img.get_pixel(px_x, px_y);
    let [r, g, b, a] = p.0;
    Ok(vec![mcp::text(
        json!({
            "r": r, "g": g, "b": b, "a": a,
            "hex": format!("#{r:02X}{g:02X}{b:02X}")
        })
        .to_string(),
    )])
}
