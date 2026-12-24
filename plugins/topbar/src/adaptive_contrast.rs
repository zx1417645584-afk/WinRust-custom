//! Adaptive backdrop contrast for transparent topbar modes (`bar-opacity < 45%`).
//!
//! Samples a 1-pixel strip immediately outside the bar's inner screen edge so the bar
//! never samples itself (zero feedback oscillation), then smoothly raises the bar's
//! per-pixel backdrop alpha when bright content (e.g. white webpages) sits behind dark-mode
//! white text/icons, and symmetrically when dark content sits behind light-mode dark text.

use super::*;

const SAMPLE_MIN_INTERVAL_MS: u64 = 220;
const ADAPTIVE_MAX_ALPHA: u8 = 116; // ~45% smoked backdrop on pure white/dark contrast mismatch
const FADE_MS: f32 = 160.0;

struct SamplerBuf {
    dc: HDC,
    bmp: HBITMAP,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl SamplerBuf {
    const EMPTY: Self = Self { dc: null_mut(), bmp: null_mut(), bits: null_mut(), w: 0, h: 0 };

    unsafe fn ensure(&mut self, screen: HDC, w: i32, h: i32) -> bool {
        let (w, h) = (w.max(1), h.max(1));
        if !self.dc.is_null() && !self.bmp.is_null() && !self.bits.is_null() && self.w == w && self.h == h {
            return true;
        }
        if self.dc.is_null() {
            self.dc = CreateCompatibleDC(screen);
            if self.dc.is_null() {
                return false;
            }
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let next = CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if next.is_null() || bits.is_null() {
            if !next.is_null() {
                DeleteObject(next);
            }
            return false;
        }
        let prev = SelectObject(self.dc, next);
        if !self.bmp.is_null() && prev == self.bmp {
            DeleteObject(self.bmp);
        }
        self.bmp = next;
        self.bits = bits as *mut u32;
        self.w = w;
        self.h = h;
        true
    }
}

thread_local! {
    static SAMPLER: RefCell<SamplerBuf> = const { RefCell::new(SamplerBuf::EMPTY) };
    static LAST_SAMPLE_MS: Cell<u64> = const { Cell::new(0) };
    static TARGET_BOOST: Cell<f32> = const { Cell::new(0.0) }; // 0.0 = pure base alpha, 1.0 = full adaptive tint
    static CUR_BOOST: Cell<(f32, u64)> = const { Cell::new((0.0, 0)) };
}

/// Pure Rec.601 normalized luminance (0.0 = black, 1.0 = white) from a BGRA pixel.
#[inline]
pub(crate) fn bgra_luma(px: u32) -> f32 {
    let r = ((px >> 16) & 255) as f32;
    let g = ((px >> 8) & 255) as f32;
    let b = (px & 255) as f32;
    (0.299 * r + 0.587 * g + 0.114 * b) / 255.0
}

/// Computes normalized adaptive contrast boost in `0.0..=1.0` from full-bar and clock/tray-zone luminance.
pub(crate) fn compute_boost(light_theme: bool, lum_all: f32, lum_tray: f32) -> f32 {
    if !light_theme {
        // Dark theme (white clock/icons): protect against bright/white pages behind bar or clock zone.
        let eff = lum_all.max(lum_tray * 0.96);
        ((eff - 0.46) / (0.72 - 0.46)).clamp(0.0, 1.0)
    } else {
        // Light theme (dark clock/icons): protect against dark content behind bar or clock zone.
        let eff = lum_all.min(lum_tray);
        ((0.54 - eff) / (0.54 - 0.28)).clamp(0.0, 1.0)
    }
}

/// Combines user's base bar alpha (`1..=255`) with adaptive boost (`0.0..=1.0`).
/// Always stays `<= 254` when `base_alpha < 255` so layered per-pixel mode never toggles.
pub(crate) fn blend_adaptive_alpha(base_alpha: u8, boost: f32) -> u8 {
    if base_alpha >= ADAPTIVE_MAX_ALPHA {
        return base_alpha;
    }
    let b = boost.clamp(0.0, 1.0);
    let eased = b * b * (3.0 - 2.0 * b);
    let adaptive = (base_alpha as f32 + (ADAPTIVE_MAX_ALPHA - base_alpha) as f32 * eased).round() as u8;
    adaptive.clamp(base_alpha, 254)
}

fn is_active() -> bool {
    !style().glass() && bar_alpha() < ADAPTIVE_MAX_ALPHA
}

/// Samples the 1-pixel strip immediately outside the bar's inner edge and updates target boost.
/// When `force` is true (e.g. bar just sliding in), bypasses the interval throttle and snaps immediately
/// if the bar was hidden so there is zero white-on-white flash on reveal.
pub(crate) unsafe fn poll(hwnd: HWND, force: bool) {
    if !is_active() {
        if TARGET_BOOST.replace(0.0) != 0.0 {
            CUR_BOOST.set((0.0, now_ms()));
        }
        return;
    }
    if FULLSCREEN.load(Relaxed) || (!force && DESK_HIDE.load(Relaxed)) {
        return;
    }
    let now = now_ms();
    if !force && now.saturating_sub(LAST_SAMPLE_MS.get()) < SAMPLE_MIN_INTERVAL_MS {
        return;
    }
    LAST_SAMPLE_MS.set(now);

    let [ml, mt, mr, mb] = crate::barmon::rect();
    let (mw, mh) = ((mr - ml).max(1), (mb - mt).max(1));
    let offset = sc(6).max(4);
    let (sx, sy, sw, sh, horizontal) = if vert() {
        let x = if i18n::style::side() == i18n::style::Side::Left {
            (ml + bar_h() + offset).min(mr - 1)
        } else {
            (mr - bar_h() - offset).max(ml)
        };
        (x, mt, 1, mh, false)
    } else {
        let y = if at_top() {
            (mt + bar_h() + offset).min(mb - 1)
        } else {
            (mb - bar_h() - dock_gap() - offset).max(mt)
        };
        (ml, y, mw, 1, true)
    };

    let screen = GetDC(null_mut());
    if screen.is_null() {
        return;
    }
    let sampled = SAMPLER.with_borrow_mut(|buf| {
        if !buf.ensure(screen, sw, sh) {
            return None;
        }
        if BitBlt(buf.dc, 0, 0, sw, sh, screen, sx, sy, SRCCOPY) == 0 {
            return None;
        }
        GdiFlush();
        let len = (sw * sh) as usize;
        if len == 0 {
            return None;
        }
        let px = std::slice::from_raw_parts(buf.bits, len);
        // 16 evenly spaced points across 5%..95% of the bar span
        let mut sum_all = 0.0f32;
        const N_ALL: usize = 16;
        for i in 0..N_ALL {
            let idx = ((len - 1) * (5 + i * 90 / (N_ALL - 1)) / 100).min(len - 1);
            sum_all += bgra_luma(px[idx]);
        }
        let lum_all = sum_all / N_ALL as f32;

        // 6 points across the clock & system tray tail (72%..98%)
        let mut sum_tray = 0.0f32;
        const N_TRAY: usize = 6;
        let _ = horizontal;
        for i in 0..N_TRAY {
            let idx = ((len - 1) * (72 + i * 26 / (N_TRAY - 1)) / 100).min(len - 1);
            sum_tray += bgra_luma(px[idx]);
        }
        let lum_tray = sum_tray / N_TRAY as f32;
        Some((lum_all, lum_tray))
    });
    ReleaseDC(null_mut(), screen);

    let Some((lum_all, lum_tray)) = sampled else { return };
    let next = compute_boost(style().light(), lum_all, lum_tray);
    let prev_target = TARGET_BOOST.get();
    // Small deadband avoids repaint churn on subtle video/wallpaper noise.
    if (next - prev_target).abs() >= 0.04 || (next == 0.0 && prev_target != 0.0) || (next == 1.0 && prev_target != 1.0) {
        TARGET_BOOST.set(next);
        if force && BAR_P.get() < 0.05 {
            // Snap before reveal slide so the bar rises already legible over white pages.
            CUR_BOOST.set((next, now));
        }
        if !hwnd.is_null() && IsWindowVisible(hwnd) != 0 {
            InvalidateRect(hwnd, null(), 0);
        }
    }
}

/// Returns the smoothly interpolated effective bar alpha for the current paint frame.
pub(crate) unsafe fn effective_alpha(base_alpha: u8) -> u8 {
    if style().glass() || base_alpha >= ADAPTIVE_MAX_ALPHA {
        return base_alpha;
    }
    let target = TARGET_BOOST.get();
    if !winrust_common::motion::enabled() {
        CUR_BOOST.set((target, now_ms()));
        return blend_adaptive_alpha(base_alpha, target);
    }
    let now = now_ms();
    let (mut cur, last) = CUR_BOOST.get();
    let dt = if last == 0 { FADE_MS } else { now.saturating_sub(last).min(50) as f32 };
    if cur < target {
        cur = (cur + dt / FADE_MS).min(target);
    } else if cur > target {
        cur = (cur - dt / FADE_MS).max(target);
    }
    CUR_BOOST.set((cur, now));
    if (cur - target).abs() > 0.002 {
        BUSY.set(true);
    }
    blend_adaptive_alpha(base_alpha, cur)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_theme_boosts_on_white_and_stays_clear_on_dark() {
        assert_eq!(compute_boost(false, 0.15, 0.20), 0.0);
        assert_eq!(compute_boost(false, 0.96, 0.96), 1.0);
        // Bright right-side webpage behind clock/tray triggers dark contrast even if left half is dark
        assert!(compute_boost(false, 0.25, 0.95) > 0.9);
        assert_eq!(blend_adaptive_alpha(1, 0.0), 1);
        assert_eq!(blend_adaptive_alpha(1, 1.0), ADAPTIVE_MAX_ALPHA);
        // Opaque or >=45% bars are left untouched
        assert_eq!(blend_adaptive_alpha(255, 1.0), 255);
        assert_eq!(blend_adaptive_alpha(180, 1.0), 180);
    }

    #[test]
    fn light_theme_boosts_on_dark_and_stays_clear_on_white() {
        assert_eq!(compute_boost(true, 0.92, 0.90), 0.0);
        assert_eq!(compute_boost(true, 0.10, 0.12), 1.0);
    }

    #[test]
    fn bgra_luma_matches_extremes() {
        assert!((bgra_luma(0x0000_0000) - 0.0).abs() < 0.001);
        assert!((bgra_luma(0x00FF_FFFF) - 1.0).abs() < 0.001);
    }
}
