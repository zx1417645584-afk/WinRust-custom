//! Bar background layers, fonts, offscreen frame buffer, alpha compositing, and layout metrics.

use super::*;

#[derive(Copy, Clone)]
pub(crate) struct FrameBuf {
    pub(super) dc: HDC,
    pub(super) bmp: HBITMAP,
    bits: *mut u32,
    w: i32,
    h: i32,
    dib: bool,
}

impl FrameBuf {
    pub(crate) unsafe fn release(self) {
        if !self.dc.is_null() { DeleteDC(self.dc); }
        if !self.bmp.is_null() { DeleteObject(self.bmp); }
    }

    pub(crate) const EMPTY: Self = Self { dc: null_mut(), bmp: null_mut(), bits: null_mut(), w: 0, h: 0, dib: false };
}

pub(crate) fn key_of(v: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish() | 1 // never 0, the "empty" key
}

/// Selects `next` into `dc` before deleting the previous cached bitmap; if `next` is null, keeps `old` intact.
pub(super) unsafe fn replace_dc_bitmap(dc: HDC, old: HBITMAP, next: HBITMAP) -> HBITMAP {
    if next.is_null() {
        return old;
    }
    let prev = SelectObject(dc, next);
    if !old.is_null() && prev == old {
        DeleteObject(old);
    }
    next
}

/// The bar's background for this size, side and style, redrawn only when one of them changes.
pub(super) unsafe fn bg_layer(wdc: HDC, cr: RECT) -> HDC {
    let h = cr.bottom;
    let p = pal();
    let key = key_of((cr.right, h, vert(), at_top(), i18n::style::side() == i18n::style::Side::Left, style().light(), format!("{:?}", style()), [p.bg, p.text, p.line, p.accent], SCALE.get().to_bits()));
    let (mut dc, mut bmp, k) = BG.get();
    if k == key && !dc.is_null() {
        return dc;
    }
    if dc.is_null() {
        dc = CreateCompatibleDC(wdc);
    }
    let next = CreateCompatibleBitmap(wdc, cr.right, h);
    if !next.is_null() {
        bmp = replace_dc_bitmap(dc, bmp, next);
        BG.set((dc, bmp, key));
    }
    if style().glass() {
        // clear glass: DWM shows its blur where the bar is black, and draws the rim
        fill(dc, cr, 0, 0);
        return dc;
    }
    if style() == i18n::style::Style::Win98 {
        // flat button face with the white highlight on the side that faces the windows
        fill(dc, cr, p.bg, 0);
        let edge = if at_top() { h - sc(2) } else { sc(1) };
        if !vert() { fill(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + sc(1) }, rgb(255, 255, 255), 0); }
        return dc;
    }
    if win7() {
        aero_layer(dc, cr);
        return dc;
    }
    // frosted-glass look: a hairline on top, a faint light catch under it, then the panel colour fading in
    let lit = mix(pal().bg, pal().text, 0.045);
    if vert() {
        fill(dc, cr, pal().bg, 0);
    } else {
        for y in 0..h {
            fill(dc, RECT { left: 0, top: y, right: cr.right, bottom: y + 1 }, mix(lit, pal().bg, (y as f32 / sc(18) as f32).min(1.0)), 0);
        }
    }
    winrust_common::style::backdrop(dc, cr, sc(100) as f32 / 100.0);
    if vert() {
        // the hairline faces the windows
        let x = if i18n::style::side() == i18n::style::Side::Left { cr.right - 1 } else { 0 };
        fill(dc, RECT { left: x, top: 0, right: x + 1, bottom: h }, pal().line, 0);
    }
    let edge = if at_top() { h - 1 } else { 0 }; // the hairline faces the windows
    if !vert() {
        fill(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + 1 }, pal().line, 0);
    }
    if !at_top() && !vert() {
        fill(dc, RECT { left: 0, top: 1, right: cr.right, bottom: 2 }, mix(pal().bg, pal().text, 0.08), 0);
    }
    dc
}

/// The Windows 7 style's bar background: Aero glass (a bright upper half with a sharp break to a deeper lower half,
/// and the hairline facing the windows). The bar is opaque over the desktop; this is the painted look.
pub(crate) unsafe fn aero_layer(dc: HDC, cr: RECT) {
    let p = pal();
    let h = cr.bottom;
    if vert() {
        // A vertical bar: the same dark surface, the gradient running left to right, the hairline on the screen side.
        let w = cr.right;
        let left = mix(p.bg, 0, 0.12);
        let right = mix(p.bg, p.text, 0.04);
        for x in 0..w {
            let c = if w > 1 { mix(left, right, x as f32 / (w - 1) as f32) } else { right };
            fill(dc, RECT { left: x, top: 0, right: x + 1, bottom: h }, c, 0);
        }
        let left_side = i18n::style::side() == i18n::style::Side::Left;
        let edge = if left_side { w - 1 } else { 0 };
        fill(dc, RECT { left: edge, top: 0, right: edge + 1, bottom: h }, mix(p.line, p.text, 0.12), 0);
        let catch = if left_side { 0 } else { 1 };
        fill(dc, RECT { left: catch, top: 0, right: catch + 1, bottom: h }, mix(p.bg, p.text, 0.07), 0);
        return;
    }
    let half = (h / 2).max(1);
    for y in 0..h {
        let c = if y < half {
            mix(p.bg, p.text, 0.30 - 0.18 * y as f32 / half as f32)
        } else {
            let t = (y - half) as f32 / (h - half).max(1) as f32;
            mix(mix(p.bg, 0, 0.22), mix(p.bg, p.text, 0.06), t * t)
        };
        fill(dc, RECT { left: 0, top: y, right: cr.right, bottom: y + 1 }, c, 0);
    }
    // the hairline faces the windows
    let edge = if at_top() { h - 1 } else { 0 };
    fill(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + 1 }, mix(p.line, p.text, 0.10), 0);
    if !at_top() {
        fill(dc, RECT { left: 0, top: 1, right: cr.right, bottom: 2 }, mix(p.bg, p.text, 0.07), 0);
    }
}

pub(crate) fn bar_fonts_key(scale: f32, ui: &str, icon: &str, icon_size: u8) -> u64 {
    key_of((scale.to_bits(), ui, icon, icon_size))
}

/// The bar's four fonts, made again only when the scale, icon size or style's faces change.
pub(crate) unsafe fn bar_fonts() -> [HFONT; 4] {
    let icon_size = i18n::style::icon_size();
    let pct = match opt(Opt::FontPct) { 0 => 100, p => p as i32 }; // text only (#240)
    // the Oxid dock sizes its text and its symbols from its own height; the other styles: fixed text, symbols by the setting
    let (kt, kg) = if mac_dock() { mac::side() } else { (1.0, icon_size as f32 / 100.0) };
    let key = bar_fonts_key(SCALE.get(), ui_face(), winrust_common::style::icon_face(), icon_size) ^ pct as u64 ^ key_of((kt.to_bits(), kg.to_bits()));
    let [recent, older] = FONTS.get();
    if recent.1 == key {
        return recent.0;
    }
    if older.1 == key {
        FONTS.set([older, recent]); // the other scale's set (a bar on a monitor with its own DPI): kept, not remade per paint
        return older.0;
    }
    older.0.iter().filter(|f| !f.is_null()).for_each(|&f| {
        DeleteObject(f);
    });
    let (face, gface) = (wide(ui_face()), wide(winrust_common::style::icon_face()));
    let font = |f: &[u16], px: f32, wt: i32| CreateFontW(-((px * SCALE.get()).round() as i32).max(1), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, f.as_ptr());
    let (txt, small) = ((13 * pct / 100) as f32 * kt, (12 * pct / 100) as f32 * kt);
    let fonts = [font(&face, txt, 400), font(&face, small, 400), font(&gface, (16.0 * kg).round(), 400), font(&face, txt, 600)];
    FONTS.set([(fonts, key), recent]);
    fonts
}

/// A layered window is driven either by SetLayeredWindowAttributes or by UpdateLayeredWindow; changing over takes a
/// fresh WS_EX_LAYERED. GetLayeredWindowAttributes succeeds only in the first mode.
pub(crate) unsafe fn layer(hwnd: HWND, per_pixel: bool) {
    if (GetLayeredWindowAttributes(hwnd, null_mut(), null_mut(), null_mut()) != 0) == per_pixel {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED as isize));
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
    }
    if !per_pixel {
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
    }
    InvalidateRect(hwnd, null(), 0);
}

/// The bar's back buffer. For per-pixel alpha it is a 32-bit DIB whose pixels `present` can read.
pub(crate) unsafe fn back_buffer(wdc: HDC, w: i32, h: i32, per_pixel: bool) -> (HBITMAP, *mut u32) {
    if !per_pixel {
        return (CreateCompatibleBitmap(wdc, w, h), null_mut());
    }
    let mut bmi: BITMAPINFO = zeroed();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    (bmi.bmiHeader.biWidth, bmi.bmiHeader.biHeight) = (w.max(1), -h.max(1));
    (bmi.bmiHeader.biPlanes, bmi.bmiHeader.biBitCount) = (1, 32);
    let mut bits = null_mut();
    let bmp = CreateDIBSection(wdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    (bmp, bits as *mut u32)
}

/// Reuses the bar's offscreen back buffer across paints, reallocating only when size or alpha mode changes.
pub(crate) unsafe fn frame_buffer(slot: &Cell<FrameBuf>, wdc: HDC, w: i32, h: i32, dib: bool) -> (HDC, *mut u32) {
    let (w, h) = (w.max(1), h.max(1));
    let mut f = slot.get();
    if !f.dc.is_null() && !f.bmp.is_null() && f.w == w && f.h == h && f.dib == dib {
        return (f.dc, f.bits);
    }
    if f.dc.is_null() {
        f.dc = CreateCompatibleDC(wdc);
        if f.dc.is_null() {
            return (null_mut(), null_mut());
        }
        slot.set(f);
    }
    let (next_bmp, next_bits) = back_buffer(wdc, w, h, dib);
    if next_bmp.is_null() {
        return (null_mut(), null_mut());
    }
    f.bmp = replace_dc_bitmap(f.dc, f.bmp, next_bmp);
    (f.bits, f.w, f.h, f.dib) = (next_bits, w, h, dib);
    slot.set(f);
    (f.dc, f.bits)
}

/// The background alone, taken before anything is drawn over it; empty without per-pixel alpha.
pub(crate) unsafe fn background(bits: *mut u32, w: i32, h: i32) -> Vec<u32> {
    if bits.is_null() {
        return Vec::new();
    }
    GdiFlush();
    let px = std::slice::from_raw_parts_mut(bits, (w.max(1) * h.max(1)) as usize);
    px.iter_mut().for_each(|p| *p &= 0x00FF_FFFF);
    px.to_vec()
}

/// One premultiplied pixel: the background fades to `a`, whatever was drawn over it stays solid. GDI leaves alpha 0
/// on what it draws, so a pixel counts as drawn when its colour differs from the background's.
pub(crate) fn composite_pixel(bg: u32, fg: u32, a: u8) -> u32 {
    let (rgb, fa, a) = (fg & 0x00FF_FFFF, fg >> 24, a as u32);
    if fa == 0 {
        if rgb != bg {
            return 0xFF00_0000 | rgb;
        }
        let ch = |s: u32| (((bg >> s) & 255) * a / 255) << s;
        return (a << 24) | ch(16) | ch(8) | ch(0);
    }
    // drawn with alpha (icons): keep it, scaled-down background showing through the rest
    let out = fa + a * (255 - fa) / 255;
    let ch = |s: u32| {
        let less = ((bg >> s) & 255) * (255 - fa) * (255 - a) / (255 * 255);
        ((rgb >> s) & 255).saturating_sub(less).min(out) << s
    };
    (out << 24) | ch(16) | ch(8) | ch(0)
}

/// Puts the back buffer on screen (plain copy or per-pixel `alpha`); `dim_amount > 0` darkens DIB pixels in place.
pub(crate) unsafe fn present(hwnd: HWND, wdc: HDC, dc: HDC, bits: *mut u32, bg: &[u32], cr: RECT, alpha: u8, per_pixel: bool, dim_amount: u8) -> bool {
    if !per_pixel || bits.is_null() {
        if dim_amount > 0 && !bits.is_null() && cr.right > 0 && cr.bottom > 0 { GdiFlush(); crate::dim::darken_pixels(std::slice::from_raw_parts_mut(bits, (cr.right * cr.bottom) as usize), dim_amount); }
        return BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY) != 0;
    }
    GdiFlush();
    let px = std::slice::from_raw_parts_mut(bits, bg.len());
    px.iter_mut().zip(bg).for_each(|(p, &b)| *p = composite_pixel(b, *p, alpha));
    if dim_amount > 0 { crate::dim::darken_pixels(px, dim_amount); }
    let size = SIZE { cx: cr.right, cy: cr.bottom };
    let from = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    UpdateLayeredWindow(hwnd, null_mut(), null(), &size, dc, &from, 0, &blend, ULW_ALPHA) != 0
}

thread_local! {
    static PER_PIXEL_BUF: Cell<(isize, *mut u32, i32, i32)> = const { Cell::new((0, null_mut(), 0, 0)) };
}

pub(crate) struct PerPixelFrame;

impl Drop for PerPixelFrame {
    fn drop(&mut self) {
        PER_PIXEL_BUF.set((0, null_mut(), 0, 0));
    }
}

/// Registers the active 32-bit per-pixel bar DIB so `fill_translucent` / `wash_translucent`
/// can blend anti-aliased semi-transparent pills directly without producing opaque GDI blocks.
pub(crate) fn per_pixel_frame(dc: HDC, bits: *mut u32, w: i32, h: i32) -> PerPixelFrame {
    PER_PIXEL_BUF.set((dc as isize, bits, w, h));
    PerPixelFrame
}

#[inline]
pub(super) fn blend_per_pixel_fg(dst: &mut u32, src_rgb: [u32; 3], cov: f32) {
    let fa = (cov.clamp(0.0, 1.0) * 255.0).round() as u32;
    if fa == 0 {
        return;
    }
    let p = *dst;
    let da = p >> 24;
    let inv = 255 - fa;
    let out_a = fa + da * inv / 255;
    let out_r = (src_rgb[0] * fa + ((p >> 16) & 255) * inv) / 255;
    let out_g = (src_rgb[1] * fa + ((p >> 8) & 255) * inv) / 255;
    let out_b = (src_rgb[2] * fa + (p & 255) * inv) / 255;
    *dst = (out_a << 24) | (out_r << 16) | (out_g << 8) | out_b;
}

/// Draws an anti-aliased semi-transparent rounded rectangle directly onto the active per-pixel bar DIB.
/// Preserves the `composite_pixel` invariant (`rgb = fg_premul + bg * (1 - fa)`) so overlays and
/// DirectWrite text drawn on top stay mathematically exact at any bar opacity (including 0%).
pub(crate) unsafe fn fill_translucent(dc: HDC, r: RECT, c: u32, a: f32, rad: i32) -> bool {
    let (fdc, bits, fw, fh) = PER_PIXEL_BUF.get();
    if fdc != dc as isize || bits.is_null() {
        return false;
    }
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 || a <= 0.004 {
        return true;
    }
    GdiFlush();
    let px = std::slice::from_raw_parts_mut(bits, (fw * fh) as usize);
    let rad = if style().square() { 0.0 } else { (rad.max(0) as f32) / 2.0 };
    let radius = rad.min(w / 2.0).min(h / 2.0).max(0.0);
    let (x0, y0, x1, y1) = (r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
    // COLORREF is 0x00BBGGRR -> [R, G, B]
    let src_rgb = [c & 255, (c >> 8) & 255, (c >> 16) & 255];
    let (ya, yb) = ((y0.floor() as i32).max(0), (y1.ceil() as i32).min(fh));
    let (xa, xb) = ((x0.floor() as i32).max(0), (x1.ceil() as i32).min(fw));
    if xa >= xb || ya >= yb {
        return true;
    }
    for yy in ya..yb {
        let py = yy as f32 + 0.5;
        let cv = ((py + 0.5).min(y1) - (py - 0.5).max(y0)).clamp(0.0, 1.0) * a;
        let dy = if py < y0 + radius { y0 + radius - py } else if py > y1 - radius { py - (y1 - radius) } else { 0.0 };
        let row = &mut px[(yy * fw) as usize..((yy + 1) * fw) as usize];
        if dy <= 0.0 || radius < 0.5 {
            row[xa as usize..xb as usize].iter_mut().for_each(|p| blend_per_pixel_fg(p, src_rgb, cv));
            continue;
        }
        let (la, rb) = (((x0 + radius).ceil() as i32).clamp(xa, xb), ((x1 - radius).floor() as i32).clamp(xa, xb));
        for xx in xa..la {
            let dx = x0 + radius - (xx as f32 + 0.5);
            let cov = if dx <= 0.0 { 1.0 } else { (0.5 - ((dx * dx + dy * dy).sqrt() - radius)).clamp(0.0, 1.0) };
            blend_per_pixel_fg(&mut row[xx as usize], src_rgb, cov * a);
        }
        if la < rb {
            row[la as usize..rb as usize].iter_mut().for_each(|p| blend_per_pixel_fg(p, src_rgb, a));
        }
        for xx in rb.max(la)..xb {
            let dx = xx as f32 + 0.5 - (x1 - radius);
            let cov = if dx <= 0.0 { 1.0 } else { (0.5 - ((dx * dx + dy * dy).sqrt() - radius)).clamp(0.0, 1.0) };
            blend_per_pixel_fg(&mut row[xx as usize], src_rgb, cov * a);
        }
    }
    true
}

/// Soft frosted glass hover/active/press highlight for transparent (`per_pixel`) bars.
/// Returns `false` outside a per-pixel bar paint so opaque bars keep their native solid fills.
pub(crate) unsafe fn wash_translucent(dc: HDC, r: RECT, lit: f32, accent_t: f32, rad: i32) -> bool {
    let total = (lit + accent_t * 0.5).clamp(0.0, 0.42);
    if total <= 0.004 {
        return PER_PIXEL_BUF.get().0 == dc as isize;
    }
    let base = if style().light() { rgb(20, 24, 34) } else { rgb(255, 255, 255) };
    let tint = if accent_t > 0.01 { mix(base, pal().accent, (accent_t * 1.4).clamp(0.0, 0.65)) } else { base };
    let alpha = if style().light() { total * 0.75 } else { total };
    fill_translucent(dc, r, tint, alpha, rad)
}

/// The background's alpha for the chosen bar opacity. Never 0: a layered window's fully clear pixels let clicks
/// through, and the bar's buttons must still take them at 0 %.
pub(crate) fn bar_alpha() -> u8 {
    ((255 * i18n::style::bar_opacity() as u32 / 100) as u8).max(1)
}

/// Vertical inset of the bar's buttons from the bar's top and bottom edges; the Windows 7 style is a little lower.
pub(crate) fn bar_btn_inset() -> i32 {
    sc(if win7() { 5 } else { 4 })
}

/// Corner radius of the bar's app buttons.
pub(crate) fn bar_btn_rad() -> i32 {
    sc(if win7() { 7 } else { 8 })
}

/// Distance from a button's bottom edge to the running-app mark.
pub(crate) fn bar_mark_gap() -> i32 {
    sc(if win7() { 3 } else { 4 })
}

/// Left padding of a labeled button and the gap between its icon and its label.
pub(crate) fn bar_label_pad() -> (i32, i32) {
    if win7() { (sc(7), sc(5)) } else { (sc(8), sc(6)) }
}

/// Largest icon a compact (icon-only) bar button draws.
pub(crate) fn bar_compact_icon() -> i32 {
    if win7() { icon_px().min(sc(22)) } else { icon_px() }
}

