//! Overlay visuel "l'IA controle le PC" : halo lumineux sur les bords de l'ecran
//! + couronne/glow autour du curseur qui le suit, avec pulse a chaque action.
//!
//! Deux fenetres layered (per-pixel alpha) : click-through, topmost, sans vol de
//! focus, et EXCLUES des captures d'ecran (WDA_EXCLUDEFROMCAPTURE) pour ne pas
//! polluer les screenshots de l'IA. Tout vit dans un thread dedie (HWND/HDC non Send).

use core::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, GetDC, ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetSystemMetrics, PeekMessageW,
    RegisterClassExW, SetWindowDisplayAffinity, TranslateMessage, UpdateLayeredWindow, MSG,
    PM_REMOVE, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    ULW_ALPHA, WDA_EXCLUDEFROMCAPTURE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

/// Handle leger pour signaler une action (pulse) depuis le thread principal.
pub struct OverlayHandle {
    action: Arc<AtomicU64>,
}

impl OverlayHandle {
    /// Declenche un flash de l'overlay (a appeler quand l'IA effectue une action).
    pub fn pulse(&self) {
        self.action.fetch_add(1, Ordering::Relaxed);
    }
}

/// Lance l'overlay sur un thread dedie. Retourne None si desactive (PC_CONTROL_OVERLAY=0).
pub fn spawn() -> Option<OverlayHandle> {
    if matches!(
        std::env::var("PC_CONTROL_OVERLAY").ok().as_deref(),
        Some("0") | Some("false") | Some("False")
    ) {
        return None;
    }
    let action = Arc::new(AtomicU64::new(0));
    let action_for_thread = action.clone();
    thread::Builder::new()
        .name("pc-control-overlay".into())
        .spawn(move || unsafe { run(action_for_thread) })
        .ok();
    Some(OverlayHandle { action })
}

const CURSOR_W: i32 = 220; // fenetre de la couronne (centree sur le curseur)
const COL: (u8, u8, u8) = (217, 119, 87); // orange Claude #D97757

/// Surface DIB 32bpp top-down + ressources GDI associees.
struct Dib {
    mem_dc: HDC,
    bits: *mut u32,
    width: i32,
    height: i32,
}

#[inline]
fn argb_premul(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let a16 = a as u32;
    let pr = (r as u32 * a16 / 255) & 0xFF;
    let pg = (g as u32 * a16 / 255) & 0xFF;
    let pb = (b as u32 * a16 / 255) & 0xFF;
    (a16 << 24) | (pr << 16) | (pg << 8) | pb
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

unsafe fn create_window(x: i32, y: i32, w_px: i32, h_px: i32) -> Option<HWND> {
    unsafe {
        let hmodule = GetModuleHandleW(PCWSTR::null()).ok()?;
        let hinstance: HINSTANCE = hmodule.into();
        let class_name = w!("PcControlOverlayClass");

        // Enregistrer la classe une seule fois (le 2e appel echoue sans danger).
        let wc = WNDCLASSEXW {
            cbSize: core::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex,
            class_name,
            w!(""),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            w_px,
            h_px,
            None,
            None,
            Some(hinstance),
            None,
        )
        .ok()?;

        // Exclure des captures d'ecran (BitBlt / Windows.Graphics.Capture / DXGI).
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        Some(hwnd)
    }
}

unsafe fn create_dib(width: i32, height: i32) -> Option<Dib> {
    unsafe {
        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // negatif => top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0 as u32,
            ..Default::default()
        };
        let mut bits_ptr: *mut c_void = core::ptr::null_mut();
        let hbmp: HBITMAP =
            CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0).ok()?;
        let _old: HGDIOBJ = SelectObject(mem_dc, hbmp.into());
        ReleaseDC(None, screen_dc);
        Some(Dib {
            mem_dc,
            bits: bits_ptr as *mut u32,
            width,
            height,
        })
    }
}

unsafe fn present(hwnd: HWND, dib: &Dib, sx: i32, sy: i32) {
    unsafe {
        let pt_dst = POINT { x: sx, y: sy };
        let size = SIZE {
            cx: dib.width,
            cy: dib.height,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&pt_dst as *const POINT),
            Some(&size as *const SIZE),
            Some(dib.mem_dc),
            Some(&pt_src as *const POINT),
            COLORREF(0),
            Some(&blend as *const BLENDFUNCTION),
            ULW_ALPHA,
        );
    }
}

/// Dessine le halo des bords (intensite 0..1). Ne touche que les bandes de bord.
fn draw_border(dib: &Dib, intensity: f32) {
    let w = dib.width;
    let h = dib.height;
    let band = 70.min(w / 2).min(h / 2);
    if band <= 0 {
        return;
    }
    let buf = dib.bits;
    let put = |x: i32, y: i32, d: i32| {
        let f = 1.0 - d as f32 / band as f32;
        let a = (intensity * f * f * 255.0).clamp(0.0, 255.0) as u8;
        let idx = (y * w + x) as isize;
        unsafe {
            *buf.offset(idx) = argb_premul(COL.0, COL.1, COL.2, a);
        }
    };
    // Bandes haut + bas (largeur complete)
    for y in 0..band {
        for x in 0..w {
            let dx = x.min(w - 1 - x);
            put(x, y, y.min(dx)); // haut
            put(x, h - 1 - y, y.min(dx)); // bas
        }
    }
    // Bandes gauche + droite (lignes du milieu, coins deja faits)
    for y in band..(h - band) {
        for x in 0..band {
            put(x, y, x); // gauche
            put(w - 1 - x, y, x); // droite
        }
    }
}

/// Dessine la couronne/glow autour du curseur (anneau lumineux + halo + respiration/pulse).
fn draw_cursor(dib: &Dib, t: f32, pulse: f32) {
    let w = dib.width;
    let h = dib.height;
    let cx = w as f32 / 2.0;
    let cy = h as f32 / 2.0;
    let tau = std::f32::consts::TAU;
    let breath = 0.72 + 0.18 * (t * tau / 2.2).sin();
    let intensity = (breath + 0.55 * pulse).min(1.25);
    let ring_r = 24.0 + 2.0 * (t * tau / 2.2).sin() + 8.0 * pulse;
    let sigma = 6.0 + 4.0 * pulse;
    let halo_sigma = sigma * 2.6;
    let fill_sigma = ring_r * 0.95; // rayon du glow rempli (fond) derriere le curseur
    let buf = dib.bits;
    for y in 0..h {
        let fy = y as f32 - cy;
        let row = (y * w) as isize;
        for x in 0..w {
            let fx = x as f32 - cx;
            let r = (fx * fx + fy * fy).sqrt();
            let dr = r - ring_r;
            // anneau lumineux
            let ring = (-(dr * dr) / (2.0 * sigma * sigma)).exp();
            // halo externe doux
            let halo = if r > ring_r {
                (-(dr * dr) / (2.0 * halo_sigma * halo_sigma)).exp() * 0.22
            } else {
                0.0
            };
            // glow rempli (fond) derriere le curseur
            let fill = (-(r * r) / (2.0 * fill_sigma * fill_sigma)).exp() * 0.36;
            let a = ((ring + halo + fill) * intensity).min(1.0);
            let alpha = (a * 238.0) as u8;
            unsafe {
                *buf.offset(row + x as isize) = argb_premul(COL.0, COL.1, COL.2, alpha);
            }
        }
    }
}

unsafe fn run(action: Arc<AtomicU64>) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw <= 0 || vh <= 0 {
            return;
        }

        let border_hwnd = match create_window(vx, vy, vw, vh) {
            Some(h) => h,
            None => return,
        };
        let cursor_hwnd = match create_window(0, 0, CURSOR_W, CURSOR_W) {
            Some(h) => h,
            None => return,
        };
        let border_dib = match create_dib(vw, vh) {
            Some(d) => d,
            None => return,
        };
        let cursor_dib = match create_dib(CURSOR_W, CURSOR_W) {
            Some(d) => d,
            None => return,
        };

        let start = Instant::now();
        let mut last_action = action.load(Ordering::Relaxed);
        let mut last_pulse: Option<Instant> = None;
        let mut last_border_i = -1.0f32;
        let mut frame: u64 = 0;

        loop {
            // Pompe de messages (non bloquante).
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            // Detection d'un pulse (compteur d'actions incremente).
            let cur = action.load(Ordering::Relaxed);
            if cur != last_action {
                last_action = cur;
                last_pulse = Some(Instant::now());
            }
            let pulse = last_pulse
                .map(|t| (1.0 - t.elapsed().as_secs_f32() / 0.8).max(0.0).powf(1.5))
                .unwrap_or(0.0);
            let t = start.elapsed().as_secs_f32();

            // Couronne : suit le curseur + respiration (60 Hz, peu couteux).
            let mut cp = POINT::default();
            let _ = GetCursorPos(&mut cp);
            draw_cursor(&cursor_dib, t, pulse);
            present(cursor_hwnd, &cursor_dib, cp.x - CURSOR_W / 2, cp.y - CURSOR_W / 2);

            // Bord : redessine seulement quand l'intensite change (throttle 1 frame/2).
            let border_i = 0.26 + 0.55 * pulse;
            if (border_i - last_border_i).abs() > 0.008 && frame % 2 == 0 {
                draw_border(&border_dib, border_i);
                present(border_hwnd, &border_dib, vx, vy);
                last_border_i = border_i;
            }

            frame = frame.wrapping_add(1);
            thread::sleep(Duration::from_millis(16));
        }
    }
}
