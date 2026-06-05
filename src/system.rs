//! Operations systeme : execution de commandes Windows, presse-papiers, fenetres.

use crate::mcp::{self, ToolResult};
use crate::tools::{arg_bool, arg_i64, arg_str, req_str};
use serde_json::{json, Value};
use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use core::ffi::c_void;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, TRUE};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
    SW_RESTORE,
};

// --- Execution de commandes ---

pub fn run_command(args: &Value) -> ToolResult {
    let command = req_str(args, "command")?;
    let shell = arg_str(args, "shell").unwrap_or("powershell");
    let timeout_ms = arg_i64(args, "timeout_ms").unwrap_or(60_000).max(0) as u64;

    let mut cmd = if shell == "cmd" {
        let mut c = Command::new("cmd");
        c.args(["/C", command]);
        c
    } else {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-Command", command]);
        c
    };
    if let Some(cwd) = arg_str(args, "cwd") {
        cmd.current_dir(cwd);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn()?;
    // Lire stdout/stderr dans des threads dedies pour eviter tout blocage de buffer.
    let mut out_pipe = child.stdout.take().expect("stdout pipe");
    let mut err_pipe = child.stderr.take().expect("stderr pipe");
    let out_handle = thread::spawn(move || {
        let mut s = Vec::new();
        let _ = out_pipe.read_to_end(&mut s);
        s
    });
    let err_handle = thread::spawn(move || {
        let mut s = Vec::new();
        let _ = err_pipe.read_to_end(&mut s);
        s
    });

    let start = Instant::now();
    let mut timed_out = false;
    let exit_code = loop {
        match child.try_wait()? {
            Some(status) => break status.code().unwrap_or(-1),
            None => {
                if timeout_ms > 0 && start.elapsed() >= Duration::from_millis(timeout_ms) {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break -1;
                }
                thread::sleep(Duration::from_millis(15));
            }
        }
    };

    let stdout = String::from_utf8_lossy(&out_handle.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&err_handle.join().unwrap_or_default()).into_owned();

    Ok(vec![mcp::text(
        json!({
            "stdout": stdout,
            "stderr": stderr,
            "exit_code": exit_code,
            "timed_out": timed_out
        })
        .to_string(),
    )])
}

// --- Presse-papiers ---

pub fn get_clipboard() -> ToolResult {
    let mut cb = arboard::Clipboard::new()?;
    let text = cb.get_text().unwrap_or_default();
    Ok(vec![mcp::text(text)])
}

pub fn set_clipboard(args: &Value) -> ToolResult {
    let text = req_str(args, "text")?;
    let mut cb = arboard::Clipboard::new()?;
    cb.set_text(text.to_string())?;
    Ok(vec![mcp::text("presse-papiers mis a jour")])
}

// --- Gestion des fenetres (Win32) ---

struct WinInfo {
    hwnd: i64,
    title: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    minimized: bool,
    pid: u32,
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = unsafe { &mut *(lparam.0 as *mut Vec<WinInfo>) };

    if unsafe { IsWindowVisible(hwnd) }.as_bool() {
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len > 0 {
            let mut buf = vec![0u16; len as usize + 1];
            let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
            let title = String::from_utf16_lossy(&buf[..copied as usize]);

            let mut rect = RECT::default();
            let _ = unsafe { GetWindowRect(hwnd, &mut rect) };

            let mut pid: u32 = 0;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32)) };

            let minimized = unsafe { IsIconic(hwnd) }.as_bool();

            list.push(WinInfo {
                hwnd: hwnd.0 as usize as i64,
                title,
                x: rect.left,
                y: rect.top,
                width: (rect.right - rect.left).max(0) as u32,
                height: (rect.bottom - rect.top).max(0) as u32,
                minimized,
                pid,
            });
        }
    }
    TRUE
}

fn enumerate() -> Result<Vec<WinInfo>, Box<dyn std::error::Error>> {
    let mut list: Vec<WinInfo> = Vec::new();
    unsafe {
        EnumWindows(Some(enum_proc), LPARAM(&mut list as *mut Vec<WinInfo> as isize))?;
    }
    Ok(list)
}

pub fn list_windows(args: &Value) -> ToolResult {
    let _visible_only = arg_bool(args, "visible_only").unwrap_or(true); // l'enum ne garde deja que les visibles titres
    let filter = arg_str(args, "title_contains").map(|s| s.to_lowercase());

    let wins = enumerate()?;
    let out: Vec<Value> = wins
        .iter()
        .filter(|w| match &filter {
            Some(needle) => w.title.to_lowercase().contains(needle),
            None => true,
        })
        .map(|w| {
            json!({
                "hwnd": w.hwnd,
                "title": w.title,
                "pid": w.pid,
                "x": w.x,
                "y": w.y,
                "width": w.width,
                "height": w.height,
                "is_minimized": w.minimized
            })
        })
        .collect();

    Ok(vec![mcp::text(Value::Array(out).to_string())])
}

pub fn focus_window(args: &Value) -> ToolResult {
    let target: HWND = if let Some(h) = arg_i64(args, "hwnd") {
        HWND(h as usize as *mut c_void)
    } else if let Some(t) = arg_str(args, "title") {
        let wins = enumerate()?;
        let needle = t.to_lowercase();
        let found = wins
            .iter()
            .find(|w| w.title.to_lowercase().contains(&needle))
            .ok_or_else(|| format!("aucune fenetre dont le titre contient '{t}'"))?;
        HWND(found.hwnd as usize as *mut c_void)
    } else {
        return Err("'hwnd' ou 'title' requis".into());
    };

    unsafe {
        let _ = ShowWindow(target, SW_RESTORE);
        let _ = BringWindowToTop(target);
        let _ = SetForegroundWindow(target);
    }

    Ok(vec![mcp::text("fenetre mise au premier plan")])
}
