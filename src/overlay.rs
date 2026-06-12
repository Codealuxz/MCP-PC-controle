//! Overlay visuel "l'IA controle le PC", style Claude in Chrome : bordure orange
//! nette sur le perimetre de l'ecran, curseur virtuel (disque orange + spark) qui
//! suit la souris, et pill de statut en haut ("L'IA controle ce PC" + Stopper).
//! N'apparait qu'apres un appel MCP et s'efface HOLD_SECS apres le dernier.
//!
//! Trois fenetres layered (per-pixel alpha) : bordure et curseur click-through,
//! pill cliquable (les pixels alpha=0 laissent passer les clics). Topmost, sans
//! vol de focus. Option PC_CONTROL_OVERLAY_HIDE=1 pour les exclure des captures
//! (WDA_EXCLUDEFROMCAPTURE) ; DESACTIVE par defaut car sur un PC streame (Shadow)
//! ou capture (OBS, Discord, Teams) cette protection est vue comme du DRM et
//! masque l'overlay du flux. Tout vit dans un thread dedie (HWND/HDC non Send).

use core::ffi::c_void;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DrawTextW, GetDC, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DT_CALCRECT, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBITMAP, HDC, HFONT, HGDIOBJ,
    OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetSystemMetrics,
    LoadCursorW, PeekMessageW, RegisterClassExW, SetWindowDisplayAffinity, ShowWindow,
    TranslateMessage, UpdateLayeredWindow, IDC_HAND, MSG, PM_REMOVE, SM_CXSCREEN,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE,
    SW_SHOWNA, ULW_ALPHA, WDA_EXCLUDEFROMCAPTURE, WM_LBUTTONDOWN, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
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

const CURSOR_W: i32 = 140; // fenetre du curseur virtuel (centree sur la souris)
const ORANGE: (u8, u8, u8) = (217, 119, 87); // orange Claude #D97757
const HOLD_SECS: f32 = 10.0; // duree d'affichage apres le dernier appel MCP
const BLOCK_SECS: u64 = 30; // duree de suspension du controle au clic sur Stopper

// Pill de statut (fond sombre chaud, texte creme, accents Claude).
const PILL_BG: (u8, u8, u8) = (33, 31, 28);
const PILL_TEXT: (u8, u8, u8) = (244, 242, 236);
const PILL_SEP: (u8, u8, u8) = (74, 70, 63);
const PILL_STOP: (u8, u8, u8) = (255, 148, 134); // "Stopper"
const PILL_RESUME: (u8, u8, u8) = (143, 217, 168); // "Reprendre"
const PILL_DOT_PAUSED: (u8, u8, u8) = (138, 134, 128);

/// Instant (ms UNIX) jusqu'auquel tout appel MCP est suspendu (bouton Stopper).
static BLOCK_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
/// Abscisse (px fenetre pill) a partir de laquelle un clic = zone Stopper.
static STOP_ZONE_LEFT: AtomicI32 = AtomicI32::new(i32::MAX);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Suspend tout appel MCP pendant BLOCK_SECS secondes.
fn block_control() {
    BLOCK_UNTIL_MS.store(now_ms() + BLOCK_SECS * 1000, Ordering::Relaxed);
}

/// True si l'utilisateur a suspendu le controle (lu depuis tools::call).
pub fn control_blocked() -> bool {
    now_ms() < BLOCK_UNTIL_MS.load(Ordering::Relaxed)
}

/// Secondes de suspension restantes (0 si le controle est actif).
pub fn block_remaining_secs() -> u64 {
    let until = BLOCK_UNTIL_MS.load(Ordering::Relaxed);
    let now = now_ms();
    if now < until {
        (until - now).div_ceil(1000)
    } else {
        0
    }
}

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

/// Composition "source over" en alpha premultiplie.
#[inline]
fn over_premul(dst: u32, src: u32) -> u32 {
    let sa = src >> 24;
    if sa == 255 {
        return src;
    }
    let inv = 255 - sa;
    let blend = |shift: u32| -> u32 {
        let d = (dst >> shift) & 0xFF;
        let s = (src >> shift) & 0xFF;
        (s + d * inv / 255) & 0xFF
    };
    (blend(24) << 24) | (blend(16) << 16) | (blend(8) << 8) | blend(0)
}

/// (r,g,b) -> COLORREF GDI (0x00BBGGRR).
#[inline]
fn colorref(c: (u8, u8, u8)) -> COLORREF {
    COLORREF((c.0 as u32) | ((c.1 as u32) << 8) | ((c.2 as u32) << 16))
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Fenetre de la pill : un clic sur la zone "Stopper" suspend le controle
/// BLOCK_SECS secondes ; un clic pendant la suspension le reprend immediatement.
unsafe extern "system" fn pill_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_LBUTTONDOWN => {
                let x = (lp.0 as u32 & 0xFFFF) as u16 as i16 as i32;
                if control_blocked() {
                    BLOCK_UNTIL_MS.store(0, Ordering::Relaxed);
                    eprintln!("[pc-control-mcp] controle repris par l'utilisateur");
                } else if x >= STOP_ZONE_LEFT.load(Ordering::Relaxed) {
                    block_control();
                    eprintln!("[pc-control-mcp] controle suspendu {BLOCK_SECS}s par l'utilisateur");
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Applique (ou non) l'exclusion des captures d'ecran. DESACTIVE par defaut :
/// sur un PC streame (Shadow) ou capture (OBS, Discord, Teams),
/// WDA_EXCLUDEFROMCAPTURE est interprete comme une protection DRM -> fausse
/// alerte "contenu protege" et overlay masque du flux. Opt-in via
/// PC_CONTROL_OVERLAY_HIDE=1 sur un PC physique.
unsafe fn apply_capture_hide(hwnd: HWND) {
    if matches!(
        std::env::var("PC_CONTROL_OVERLAY_HIDE").ok().as_deref(),
        Some("1") | Some("true") | Some("True")
    ) {
        unsafe {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
    }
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
        apply_capture_hide(hwnd);
        Some(hwnd)
    }
}

/// Cree la fenetre de la pill : layered (per-pixel alpha, donc antialiasee) mais
/// cliquable (pas de WS_EX_TRANSPARENT : les pixels opaques recoivent les clics,
/// les pixels alpha=0 laissent passer). Creee CACHEE, affichee par la boucle run.
unsafe fn create_pill(x: i32, y: i32, w_px: i32, h_px: i32) -> Option<HWND> {
    unsafe {
        let hmodule = GetModuleHandleW(PCWSTR::null()).ok()?;
        let hinstance: HINSTANCE = hmodule.into();
        let class_name = w!("PcControlPillClass");
        let wc = WNDCLASSEXW {
            cbSize: core::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(pill_wndproc),
            hInstance: hinstance,
            lpszClassName: class_name,
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex,
            class_name,
            w!(""),
            WS_POPUP,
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
        apply_capture_hide(hwnd);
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

unsafe fn present(hwnd: HWND, dib: &Dib, sx: i32, sy: i32) -> bool {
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
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&pt_dst as *const POINT),
            Some(&size as *const SIZE),
            Some(dib.mem_dc),
            Some(&pt_src as *const POINT),
            COLORREF(0),
            Some(&blend as *const BLENDFUNCTION),
            ULW_ALPHA,
        )
        .is_ok()
    }
}

/// Remplit le DIB de transparent (pour effacer l'overlay quand il disparait).
fn clear_dib(dib: &Dib) {
    let n = (dib.width * dib.height) as isize;
    let buf = dib.bits;
    for i in 0..n {
        unsafe {
            *buf.offset(i) = 0;
        }
    }
}

/// Distance signee a un rectangle arrondi centre en (0,0) de demi-tailles
/// (bx,by) hors rayon, rayon r. Negatif a l'interieur.
#[inline]
fn sd_round_rect(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - bx;
    let qy = py.abs() - by;
    let mx = qx.max(0.0);
    let my = qy.max(0.0);
    (mx * mx + my * my).sqrt() + qx.max(qy).min(0.0) - r
}

/// Bordure style Claude in Chrome : trait orange net (~3px, coins arrondis)
/// colle au bord de l'ecran + glow doux qui s'estompe vers l'interieur.
/// Ne touche que les bandes de bord. `vis` 0..1, `pulse` 0..1.
fn draw_border(dib: &Dib, vis: f32, pulse: f32) {
    let w = dib.width;
    let h = dib.height;
    const MARGIN: f32 = 2.0; // ecart du bord physique
    const RADIUS: f32 = 14.0; // rayon des coins
    const THICK: f32 = 3.0; // epaisseur du trait
    const GLOW: f32 = 30.0; // portee du glow interieur
    let band = ((MARGIN + RADIUS + GLOW) as i32 + 4).min(w / 2).min(h / 2);
    if band <= 0 {
        return;
    }
    let line_a = (205.0 + 50.0 * pulse) * vis;
    let glow_a = (52.0 + 72.0 * pulse) * vis;
    let cx = w as f32 / 2.0;
    let cy = h as f32 / 2.0;
    let bx = cx - MARGIN - RADIUS;
    let by = cy - MARGIN - RADIUS;
    let buf = dib.bits;
    let put = |x: i32, y: i32| {
        let d = sd_round_rect(x as f32 + 0.5 - cx, y as f32 + 0.5 - cy, bx, by, RADIUS);
        // Trait net (couverture antialiasee 1px) + glow interieur quadratique.
        let line = (THICK / 2.0 - d.abs() + 0.5).clamp(0.0, 1.0);
        let glow = if d < 0.0 {
            let g = (1.0 + d / GLOW).max(0.0);
            g * g
        } else {
            0.0
        };
        let a = (line * line_a + glow * glow_a).min(255.0) as u8;
        let idx = (y * w + x) as isize;
        unsafe {
            *buf.offset(idx) = argb_premul(ORANGE.0, ORANGE.1, ORANGE.2, a);
        }
    };
    // Bandes haut + bas (largeur complete), puis flancs gauche/droite.
    for y in 0..band {
        for x in 0..w {
            put(x, y);
            put(x, h - 1 - y);
        }
    }
    for y in band..(h - band) {
        for x in 0..band {
            put(x, y);
            put(w - 1 - x, y);
        }
    }
}

/// Curseur virtuel : simple point orange a la pointe du curseur (lisere blanc
/// pour le contraste) + onde qui s'etend a chaque appel MCP. `vis` = visibilite
/// globale (0..1), `pulse` = 1 -> 0 apres un appel.
/// Volontairement SANS animation permanente : le rendu n'est re-presente que
/// quand quelque chose change (cf. boucle run), un flux continu d'appels
/// UpdateLayeredWindow empechant l'affichage de se stabiliser sur certains
/// environnements (PC streame type Shadow).
fn draw_cursor(dib: &Dib, pulse: f32, vis: f32) {
    let w = dib.width;
    let h = dib.height;
    let cx = w as f32 / 2.0;
    let cy = h as f32 / 2.0;
    let disc_r = 7.0 * (1.0 + 0.18 * pulse);
    let ring_w = 1.5;
    let ripple_r = disc_r + 4.0 + (1.0 - pulse) * 42.0;
    let ripple_a = 0.5 * pulse;

    let buf = dib.bits;
    for y in 0..h {
        let fy = y as f32 + 0.5 - cy;
        let row = (y * w) as isize;
        for x in 0..w {
            let fx = x as f32 + 0.5 - cx;
            let r = (fx * fx + fy * fy).sqrt();

            let mut px: u32 = 0;
            // Onde du pulse (anneau orange qui s'etend et s'efface).
            if ripple_a > 0.003 {
                let cov = (2.4 - (r - ripple_r).abs() + 0.5).clamp(0.0, 1.0) * ripple_a;
                if cov > 0.0 {
                    px = over_premul(
                        px,
                        argb_premul(ORANGE.0, ORANGE.1, ORANGE.2, (cov * vis * 255.0) as u8),
                    );
                }
            }
            // Point orange.
            let disc = (disc_r - r + 0.5).clamp(0.0, 1.0);
            if disc > 0.0 {
                px = over_premul(
                    px,
                    argb_premul(ORANGE.0, ORANGE.1, ORANGE.2, (disc * vis * 255.0) as u8),
                );
            }
            // Lisere blanc au bord du point.
            let ring = (ring_w - (r - disc_r).abs() + 0.5).clamp(0.0, 1.0);
            if ring > 0.0 {
                px = over_premul(px, argb_premul(255, 255, 255, (ring * vis * 230.0) as u8));
            }
            unsafe {
                *buf.offset(row + x as isize) = px;
            }
        }
    }
}

/// Geometrie de la pill, calculee une fois au demarrage.
struct PillLayout {
    w: i32,
    h: i32,
    dot_cx: f32,
    label: RECT,
    sep_x: i32,
    btn: RECT,
}

unsafe fn measure_text(hdc: HDC, font: HFONT, text: &str) -> i32 {
    unsafe {
        let old = SelectObject(hdc, font.into());
        let mut buf: Vec<u16> = text.encode_utf16().collect();
        let mut rc = RECT::default();
        DrawTextW(hdc, &mut buf, &mut rc, DT_CALCRECT | DT_SINGLELINE);
        SelectObject(hdc, old);
        rc.right - rc.left
    }
}

const LABEL_ACTIVE: &str = "L'IA contrôle ce PC";
const LABEL_PAUSED: &str = "Suspendu — reprise dans 30s";
const BTN_STOP: &str = "Stopper";
const BTN_RESUME: &str = "Reprendre";

unsafe fn make_font(px: i32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -px, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"),
        )
    }
}

/// Calcule la geometrie de la pill en fonction de la taille de l'ecran.
unsafe fn pill_layout(screen_w: i32, label_font: HFONT, btn_font: HFONT) -> PillLayout {
    unsafe {
        let font_px = (screen_w / 110).clamp(14, 21);
        let s = font_px as f32 / 15.0;
        let pad = (16.0 * s) as i32;
        let gap = (12.0 * s) as i32;
        let dot_r = (4.5 * s).round() as i32;
        let h = (font_px as f32 * 2.5).round() as i32;

        let hdc = GetDC(None);
        let label_w = measure_text(hdc, label_font, LABEL_ACTIVE)
            .max(measure_text(hdc, label_font, LABEL_PAUSED));
        let btn_w = measure_text(hdc, btn_font, BTN_STOP)
            .max(measure_text(hdc, btn_font, BTN_RESUME));
        ReleaseDC(None, hdc);

        let dot_cx = (pad + dot_r) as f32;
        let label_left = pad + dot_r * 2 + gap;
        let sep_x = label_left + label_w + gap + (2.0 * s) as i32;
        let btn_left = sep_x + 1 + gap + (2.0 * s) as i32;
        let w = btn_left + btn_w + pad;

        STOP_ZONE_LEFT.store(sep_x, Ordering::Relaxed);
        PillLayout {
            w,
            h,
            dot_cx,
            label: RECT { left: label_left, top: 0, right: label_left + label_w, bottom: h },
            sep_x,
            btn: RECT { left: btn_left, top: 0, right: btn_left + btn_w, bottom: h },
        }
    }
}

/// Dessine la pill : fond arrondi antialiase, point de statut, libelle, action.
/// `alpha` = opacite globale 0..1 ; `paused`/`rem` = etat de la suspension.
/// Sans animation permanente (meme contrainte que draw_cursor) : re-presentee
/// uniquement quand son etat change.
unsafe fn draw_pill(dib: &Dib, lay: &PillLayout, label_font: HFONT, btn_font: HFONT,
                    paused: bool, rem: u64, alpha: f32) {
    unsafe {
        let w = dib.width;
        let h = dib.height;
        let buf = dib.bits;

        // 1) Fond : RGB pur partout (l'alpha sera recalcule en passe 3).
        let bg = ((PILL_BG.0 as u32) << 16) | ((PILL_BG.1 as u32) << 8) | PILL_BG.2 as u32;
        for i in 0..(w * h) as isize {
            *buf.offset(i) = bg;
        }
        // Separateur vertical (60% de la hauteur).
        let sep_top = (h as f32 * 0.22) as i32;
        let sep_col = ((PILL_SEP.0 as u32) << 16) | ((PILL_SEP.1 as u32) << 8) | PILL_SEP.2 as u32;
        for y in sep_top..(h - sep_top) {
            *buf.offset((y * w + lay.sep_x) as isize) = sep_col;
        }

        // 2) Textes via GDI (ClearType sur fond opaque connu).
        SetBkMode(dib.mem_dc, TRANSPARENT);
        let draw = |font: HFONT, color: (u8, u8, u8), rc: &RECT, text: &str| {
            let old = SelectObject(dib.mem_dc, font.into());
            SetTextColor(dib.mem_dc, colorref(color));
            let mut txt: Vec<u16> = text.encode_utf16().collect();
            let mut r = *rc;
            DrawTextW(dib.mem_dc, &mut txt, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dib.mem_dc, old);
        };
        let label = if paused {
            format!("Suspendu — reprise dans {rem}s")
        } else {
            LABEL_ACTIVE.to_string()
        };
        draw(label_font, PILL_TEXT, &lay.label, &label);
        if paused {
            draw(btn_font, PILL_RESUME, &lay.btn, BTN_RESUME);
        } else {
            draw(btn_font, PILL_STOP, &lay.btn, BTN_STOP);
        }

        // 3) Passe alpha : couverture du rectangle arrondi (rayon = h/2) sur
        // toute la surface, appliquee en premultipliant le RGB existant.
        let cx = w as f32 / 2.0;
        let cy = h as f32 / 2.0;
        let r = h as f32 / 2.0 - 1.0;
        let a_bg = 247.0 * alpha;
        for y in 0..h {
            let fy = y as f32 + 0.5 - cy;
            for x in 0..w {
                let fx = x as f32 + 0.5 - cx;
                let d = sd_round_rect(fx, fy, cx - 1.0 - r, cy - 1.0 - r, r);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                let idx = (y * w + x) as isize;
                let p = *buf.offset(idx);
                let a = (cov * a_bg) as u8;
                *buf.offset(idx) =
                    argb_premul((p >> 16) as u8, (p >> 8) as u8, p as u8, a);
            }
        }

        // 4) Point de statut : orange quand l'IA controle, gris quand suspendu.
        let (dc, da) = if paused {
            (PILL_DOT_PAUSED, 0.9)
        } else {
            (ORANGE, 1.0)
        };
        let dot_r = (lay.h as f32 * 0.115).max(3.5);
        let dot_cy = cy;
        let x0 = (lay.dot_cx - dot_r - 2.0).max(0.0) as i32;
        let x1 = ((lay.dot_cx + dot_r + 2.0) as i32).min(w - 1);
        let y0 = (dot_cy - dot_r - 2.0).max(0.0) as i32;
        let y1 = ((dot_cy + dot_r + 2.0) as i32).min(h - 1);
        for y in y0..=y1 {
            let fy = y as f32 + 0.5 - dot_cy;
            for x in x0..=x1 {
                let fx = x as f32 + 0.5 - lay.dot_cx;
                let dist = (fx * fx + fy * fy).sqrt();
                let cov = (dot_r - dist + 0.5).clamp(0.0, 1.0) * da * alpha;
                if cov > 0.0 {
                    let idx = (y * w + x) as isize;
                    let src = argb_premul(dc.0, dc.1, dc.2, (cov * 255.0) as u8);
                    *buf.offset(idx) = over_premul(*buf.offset(idx), src);
                }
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

        // Pill de statut : geometrie selon l'ecran principal, centree en haut.
        let screen_w = GetSystemMetrics(SM_CXSCREEN).max(vw);
        let font_px = (screen_w / 110).clamp(14, 21);
        let label_font = make_font(font_px, 500);
        let btn_font = make_font(font_px, 650);
        let lay = pill_layout(screen_w, label_font, btn_font);
        let pill_x = vx + (vw - lay.w) / 2;
        let pill_y = vy + 14;
        let pill_hwnd = create_pill(pill_x, pill_y, lay.w, lay.h);
        let pill_dib = create_dib(lay.w, lay.h);

        let mut last_action = action.load(Ordering::Relaxed);
        let mut last_pulse: Option<Instant> = None;
        let mut last_border_key = -1.0f32;
        let mut cursor_shown = false;
        let mut border_shown = false;
        let mut pill_visible = false;
        // Cles d'etat : on ne re-presente une fenetre que si sa cle change.
        // Presenter en continu (60 fps) empeche l'affichage de se stabiliser
        // sur un PC streame (Shadow) : la composition ne suit pas le rythme.
        let mut last_cursor_key = (i32::MIN, i32::MIN, -1i32, -1i32);
        let mut last_pill_key = (false, u64::MAX, -1i32);

        loop {
            // Pompe de messages (non bloquante).
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            // Detection d'un appel MCP (le compteur d'actions a change).
            let cur = action.load(Ordering::Relaxed);
            if cur != last_action {
                last_action = cur;
                last_pulse = Some(Instant::now());
            }

            // Visibilite : l'overlay n'apparait qu'apres un appel MCP et s'efface
            // HOLD_SECS apres le dernier (fade-in court, fade-out final).
            let (vis, pulse) = match last_pulse {
                Some(tp) => {
                    let e = tp.elapsed().as_secs_f32();
                    if e >= HOLD_SECS {
                        (0.0, 0.0)
                    } else {
                        let fade_in = (e / 0.15).min(1.0);
                        let fade_out = ((HOLD_SECS - e) / 1.2).clamp(0.0, 1.0);
                        let pulse = (1.0 - e / 0.45).max(0.0).powf(1.5);
                        (fade_in * fade_out, pulse)
                    }
                }
                None => (0.0, 0.0),
            };
            let rem = block_remaining_secs();
            let paused = rem > 0;

            // Pill : visible quand l'IA controle (activite recente) OU pendant la
            // suspension (compte a rebours + Reprendre). Re-presentee uniquement
            // quand son etat change (fondu, pause, compte a rebours).
            if let (Some(pill), Some(pdib)) = (pill_hwnd, pill_dib.as_ref()) {
                let alpha = if paused { 1.0 } else { vis };
                let want_visible = alpha > 0.001;
                if want_visible {
                    if !pill_visible {
                        let _ = ShowWindow(pill, SW_SHOWNA);
                        pill_visible = true;
                    }
                    let key = (paused, rem, (alpha * 40.0).round() as i32);
                    if key != last_pill_key {
                        draw_pill(pdib, &lay, label_font, btn_font, paused, rem, alpha);
                        present(pill, pdib, pill_x, pill_y);
                        last_pill_key = key;
                    }
                } else if pill_visible {
                    clear_dib(pdib);
                    present(pill, pdib, pill_x, pill_y);
                    let _ = ShowWindow(pill, SW_HIDE);
                    pill_visible = false;
                    last_pill_key = (false, u64::MAX, -1);
                }
            }

            // Curseur virtuel : suit la souris tant que visible, efface sinon.
            // Re-presente seulement si la souris a bouge ou si le fondu/pulse
            // a change de maniere perceptible.
            if vis > 0.001 {
                let mut cp = POINT::default();
                let _ = GetCursorPos(&mut cp);
                let key = (cp.x, cp.y, (vis * 40.0).round() as i32, (pulse * 40.0).round() as i32);
                if key != last_cursor_key {
                    draw_cursor(&cursor_dib, pulse, vis);
                    present(cursor_hwnd, &cursor_dib, cp.x - CURSOR_W / 2, cp.y - CURSOR_W / 2);
                    last_cursor_key = key;
                }
                cursor_shown = true;
            } else if cursor_shown {
                clear_dib(&cursor_dib);
                present(cursor_hwnd, &cursor_dib, 0, 0);
                cursor_shown = false;
                last_cursor_key = (i32::MIN, i32::MIN, -1, -1);
            }

            // Bordure : meme regle de visibilite, redessinee si l'intensite change.
            if vis > 0.001 {
                let key = vis * (1.0 + pulse);
                if (key - last_border_key).abs() > 0.004 {
                    draw_border(&border_dib, vis, pulse);
                    present(border_hwnd, &border_dib, vx, vy);
                    last_border_key = key;
                }
                border_shown = true;
            } else if border_shown {
                clear_dib(&border_dib);
                present(border_hwnd, &border_dib, vx, vy);
                border_shown = false;
                last_border_key = -1.0;
            }

            thread::sleep(Duration::from_millis(16));
        }
    }
}
