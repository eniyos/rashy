use anyhow::{anyhow, Result};
use rashy_agent::{AgentHarness, harness::{Activity, LiveStatus}};
use rashy_core::{AppConfig, SteeringHub};
use rashy_voice::{VoiceEngine, VoiceUiState};
use fontdue::Font;
use rashy_cursor::typography::{geist, draw_text_alpha, measure_text};
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::{
    Color, FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Transform,
};
#[cfg(windows)]
#[path = "notch/windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "notch/macos.rs"]
mod platform;

#[cfg(target_os = "macos")]
pub use platform::attach;
pub use platform::{rebind, registered, release_shortcut, wake};
use platform::{ensure_timer, escape_down, hide, present, run_notch_window, Window};

// Rashy's minimal notch overlay: a pure black shape that grows out of the physical notch by one
// 28 pt row, holding a small fox on the left and a thin 5-bar waveform on the right (a "Stop"
// button appears only on hover). Everything is painted in Rust with tiny_skia (CPU pixmaps) and
// Geist text is rasterized with fontdue; the window itself is a fixed maximum-size transparent
// AppKit panel anchored top-centre, so only the shape inside it animates.

/// Base design at 100% size (logical points): ~300 pt wide overall, 28 pt taller than the
/// physical notch, 16 pt side padding, small outward-curved top corners and 14 pt bottom corners.
pub const BASE_TOTAL_W: f32 = 300.0;
pub const ROW_H: f32 = 28.0;
pub const PAD_X: f32 = 16.0;
pub const FOX_SIZE: f32 = 16.0;
pub const WAVE_BARS: usize = 5;
pub const WAVE_BAR_W: f32 = 2.0;
pub const WAVE_BAR_GAP: f32 = 3.0;
pub const WAVE_W: f32 = WAVE_BARS as f32 * WAVE_BAR_W + (WAVE_BARS - 1) as f32 * WAVE_BAR_GAP;
pub const WAVE_MIN_H: f32 = 3.0;
pub const WAVE_MAX_H: f32 = 14.0;
pub const WAVE_PULSE_MIN_H: f32 = 3.2;
pub const WAVE_PULSE_MAX_H: f32 = 9.6;
pub const WAVE_REST_MIN_H: f32 = 3.0;
pub const WAVE_REST_MAX_H: f32 = 6.4;
pub const TOP_R: f32 = 8.0;
pub const BOTTOM_R: f32 = 14.0;
/// Stop label: Geist Medium, 12.5 pt (the 12–13 pt rule), sentence case.
pub const STOP_TEXT: &str = "Stop";
pub const STOP_TEXT_PX: f32 = 12.5;
pub const STOP_GAP: f32 = 12.0;
/// Single-line text slot between the fox and the waveform: Geist Medium 12.5 pt (scaled with the
/// Size slider), pure white, centred on the row. No extra rows and no size change.
pub const SLOT_TEXT_PX: f32 = 12.5;
pub const SLOT_GAP: f32 = 8.0;
pub const SLOT_BASELINE: f32 = 4.3;
/// Shown in the slot for 3 s when a task finishes without a reply to show.
pub const DONE_TEXT: &str = "Done";
/// Notchless displays: a small top-centred pill restyled to the same single-row design.
pub const FLOATING_W: f32 = 280.0;
pub const FLOATING_H: f32 = 44.0;
pub const FLOATING_REST_W: f32 = 120.0;
/// The Size slider spans 85%–125%; the window is always sized for the 125% maximum.
pub const MAX_SIZE_SCALE: f32 = 1.25;

/// Opening spring: damping ratio 0.9 (well under 1% overshoot — almost no bounce) with ω 22 rad/s,
/// which settles inside 0.1% in about 0.35 s.
pub const OPEN_OMEGA: f32 = 22.0;
pub const OPEN_ZETA: f32 = 0.9;
/// Collapsing spring: critically damped (zero overshoot) and faster than opening.
pub const CLOSE_OMEGA: f32 = 52.0;
/// While content fades out ahead of a close, the shape holds position and damps any velocity.
pub const HOLD_OMEGA: f32 = 26.0;
/// Content fades in over 100 ms once expansion starts; on close content fades first (70 ms)
/// and only then does the shape collapse.
pub const CONTENT_FADE_IN_SECS: f32 = 0.100;
pub const CLOSE_CONTENT_FADE_SECS: f32 = 0.070;
/// Reduce Motion: no shape scaling, just a short cross-fade (close faster than open).
pub const REDUCE_FADE_IN_SECS: f32 = 0.140;
pub const REDUCE_FADE_OUT_SECS: f32 = 0.100;
/// Hover reveal of the Stop button.
pub const STOP_FADE_IN_SECS: f32 = 0.140;
pub const STOP_FADE_OUT_SECS: f32 = 0.100;
/// Frame gap while a state, spring, hover fade or waveform is animating (60 fps). A notch resting
/// hidden runs no timer at all.
const ACTIVE_FRAME: Duration = Duration::from_millis(16);
/// How long the notch holds after a task finishes before folding back into the notch: 3 s showing
/// "Done" when nothing arrives, or 3 s after a reply stops updating so the reply stays readable.
/// Hovering keeps a reply open.
pub const DONE_HOLD: Duration = Duration::from_secs(3);
/// How long the notch stays open after a microphone control was touched, so pressing the key
/// opens the notch at once and a finished utterance hands over to the task without flicker.
const MIC_PULSE: Duration = Duration::from_millis(1400);

static LENS_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// Whether the tray icon is up. Without it, a window hidden to the tray could not be reopened.
static TRAY_READY: AtomicBool = AtomicBool::new(false);

pub fn tray_ready() -> bool {
    TRAY_READY.load(Ordering::Acquire)
}

pub struct NotchShared {
    pub harness: AgentHarness,
    pub voice: VoiceEngine,
    pub hub: SteeringHub,
    pub config: Arc<RwLock<AppConfig>>,
    pub open_companion: Arc<AtomicBool>,
    pub quit: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TrayCommand {
    Open,
    Quit,
}

impl TrayCommand {
    /// Menu item identifier. Windows reports 0 when the menu is dismissed.
    fn id(self) -> usize {
        match self {
            TrayCommand::Open => 1,
            TrayCommand::Quit => 2,
        }
    }

    fn from_id(id: usize) -> Option<Self> {
        [TrayCommand::Open, TrayCommand::Quit].into_iter().find(|c| c.id() == id)
    }

    /// Hands the request to the companion, which owns the app window and the exit path.
    fn signal(self, open_companion: &AtomicBool, quit: &AtomicBool) {
        match self {
            TrayCommand::Open => open_companion.store(true, Ordering::SeqCst),
            TrayCommand::Quit => quit.store(true, Ordering::SeqCst),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NotchHit {
    None,
    Shape,
    Stop,
}

/// Display measurements in logical points used to hug the hardware notch (`NSScreen`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct ScreenMetrics {
    frame_w: f32,
    frame_h: f32,
    /// `safeAreaInsets.top`: physical camera-housing height, 0 on notchless displays.
    safe_top: f32,
    /// `auxiliaryTopLeftArea.width` / `auxiliaryTopRightArea.width`, 0 when there is no notch.
    aux_left_w: f32,
    aux_right_w: f32,
    /// `screen.frame.maxY - visibleFrame.maxY`.
    menubar_h: f32,
}

impl ScreenMetrics {
    /// Typical notched MacBook (1470×956, 179×32 pt notch) used before the screen is measured.
    fn fallback() -> Self {
        Self {
            frame_w: 1470.0,
            frame_h: 956.0,
            safe_top: 32.0,
            aux_left_w: 645.5,
            aux_right_w: 645.5,
            menubar_h: 32.0,
        }
    }

    /// Notchless display (Windows and floating Macs): a small top-centred pill.
    fn floating(menubar_h: f32) -> Self {
        Self {
            frame_w: 1920.0,
            frame_h: 1080.0,
            safe_top: 0.0,
            aux_left_w: 0.0,
            aux_right_w: 0.0,
            menubar_h,
        }
    }
}

/// Resolved hardware notch: the notch on a notched Mac, or notchless floating metrics elsewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
struct NotchMetrics {
    has_notch: bool,
    notch_w: f32,
    notch_h: f32,
    menubar_h: f32,
}

impl NotchMetrics {
    fn fallback() -> Self {
        notch_metrics(ScreenMetrics::fallback())
    }
}

/// Resolves the hardware notch from screen metrics: notch width = frame width − auxiliary areas;
/// height = safe area top; menubar height = frame.maxY − visibleFrame.maxY. Without a notch the
/// overlay uses the small floating pill design (`has_notch == false`).
fn notch_metrics(screen: ScreenMetrics) -> NotchMetrics {
    let has_notch = screen.aux_left_w > 0.0 && screen.aux_right_w > 0.0 && screen.safe_top > 0.0;
    if has_notch {
        let notch_w = (screen.frame_w - screen.aux_left_w - screen.aux_right_w).max(80.0);
        let notch_h = screen.safe_top;
        let menubar_h = screen.menubar_h.max(notch_h);
        NotchMetrics { has_notch, notch_w, notch_h, menubar_h }
    } else {
        let notch_h = screen.menubar_h.max(24.0);
        NotchMetrics { has_notch, notch_w: 0.0, notch_h, menubar_h: notch_h }
    }
}

fn size_scale_from_pct(size_pct: u8) -> f32 {
    rashy_core::normalize_notch_scale_pct(size_pct as i32) as f32 / 100.0
}

/// Target size of the fully open shape at `size` (0.85–1.25). The physical notch never scales:
/// only the width added beside it and the extra row below it.
fn target_size(m: NotchMetrics, size: f32) -> (f32, f32) {
    if m.has_notch {
        (
            m.notch_w + (BASE_TOTAL_W - m.notch_w).max(0.0) * size,
            m.notch_h + ROW_H * size,
        )
    } else {
        (FLOATING_W * size, FLOATING_H * size)
    }
}

/// Closed/rest size: exactly the physical notch on notched displays; a slim sliver on floating
/// displays (the panel itself is hidden when a floating overlay is at rest).
fn rest_size(m: NotchMetrics, size: f32) -> (f32, f32) {
    if m.has_notch {
        (m.notch_w, m.notch_h)
    } else {
        (FLOATING_REST_W * size, m.notch_h.min(FLOATING_H * size))
    }
}

/// Fixed maximum window size in points (sized for the 125% maximum plus 1 pt headroom), anchored
/// top-centre. The window never resizes while animating or while the Size slider moves.
fn window_size_pt(m: NotchMetrics) -> (f32, f32) {
    let (tw, th) = target_size(m, MAX_SIZE_SCALE);
    (tw.ceil() + 1.0, th.ceil() + 1.0)
}

/// One frame of the notch shape and its content row in logical points. Shape origin `(x, y)` is
/// in window coordinates; content geometry is fixed at the fully open target's position inside
/// the window so the growing shape reveals content that does not slide around.
#[derive(Clone, Copy, Debug, PartialEq)]
struct NotchLayout {
    window_w: f32,
    window_h: f32,
    size_pct: u8,
    size: f32,
    target_w: f32,
    target_h: f32,
    w: f32,
    h: f32,
    top_r: f32,
    bottom_r: f32,
    x: f32,
    y: f32,
    floating: bool,
    notch_w: f32,
    notch_h: f32,
    /// Content row (window coordinates).
    row_y: f32,
    row_h: f32,
    row_cy: f32,
    fox_x: f32,
    fox_y: f32,
    fox_size: f32,
    wave_x: f32,
    wave_cy: f32,
    wave_w: f32,
    bar_w: f32,
    bar_gap: f32,
    pad_x: f32,
    /// Right edge of the "Stop" label and its row centre (window coordinates).
    stop_right: f32,
    stop_cy: f32,
    /// Single-line text slot between the fox and the waveform (window coordinates, never wider
    /// than the row; clamped left of the hover Stop pill while Stop is visible).
    text_left: f32,
    text_right: f32,
}

fn notch_layout(m: NotchMetrics, open: f32, size_pct: u8) -> NotchLayout {
    let size_pct = rashy_core::normalize_notch_scale_pct(size_pct as i32);
    let size = size_scale_from_pct(size_pct);
    let (window_w, window_h) = window_size_pt(m);
    let open = open.clamp(0.0, 1.02);
    let open_unit = open.clamp(0.0, 1.0);
    let (rest_w, rest_h) = rest_size(m, size);
    let (target_w, target_h) = target_size(m, size);
    let w = (rest_w + (target_w - rest_w) * open).max(0.0);
    let h = (rest_h + (target_h - rest_h) * open).max(0.0);
    let x = (window_w - w) * 0.5;
    let y = 0.0;
    let top_r = TOP_R * size * open_unit;
    let bottom_r = BOTTOM_R * size * open_unit;

    let row_h = ROW_H * size;
    // The concave top flare pulls the straight body sides in by `top_r`, so the 16 pt padding is
    // measured from the visible body edge to the content. Because geometry follows the shape as
    // it grows, fox and waveform glide out to their final positions while fading in and never
    // cross the shape edge mid-spring.
    let pad_x = PAD_X * size;
    let body_left = x + top_r;
    let body_right = x + w - top_r;
    // Vertical: the row rides on the growing bottom edge. On a notched display its bottom meets
    // the shape bottom (at full open the row fills the 28 pt below the notch exactly); floating
    // keeps the same proportional bottom inset that centres the row in the full pill. The row
    // centre is clamped so the tallest content (fox, waveform or Stop pill) always fits inside.
    let target_bottom_margin = if m.has_notch { 0.0 } else { (target_h - row_h) * 0.5 };
    let bottom_margin = target_bottom_margin * open_unit;
    let half_extent = 10.5f32.max(FOX_SIZE * size * 0.5).max(WAVE_MAX_H * size * 0.5);
    let min_cy = half_extent.min(h * 0.5);
    let max_cy = (h - half_extent).max(h * 0.5);
    let row_cy = (h - row_h * 0.5 - bottom_margin).clamp(min_cy, max_cy);
    let row_y = row_cy - row_h * 0.5;
    let fox_size = FOX_SIZE * size;
    let fox_x = body_left + pad_x;
    let fox_y = row_cy - fox_size * 0.5;
    let bar_w = WAVE_BAR_W * size;
    let bar_gap = WAVE_BAR_GAP * size;
    let wave_w = WAVE_W * size;
    let wave_x = body_right - pad_x - wave_w;
    let wave_cy = row_cy;
    let stop_right = wave_x - STOP_GAP * size;
    let stop_cy = row_cy;
    let text_left = fox_x + fox_size + SLOT_GAP * size;
    let text_right = wave_x - SLOT_GAP * size;

    NotchLayout {
        window_w,
        window_h,
        size_pct,
        size,
        target_w,
        target_h,
        w,
        h,
        top_r,
        bottom_r,
        x,
        y,
        floating: !m.has_notch,
        notch_w: m.notch_w,
        notch_h: m.notch_h,
        row_y,
        row_h,
        row_cy,
        fox_x,
        fox_y,
        fox_size,
        wave_x,
        wave_cy,
        wave_w,
        bar_w,
        bar_gap,
        pad_x,
        stop_right,
        stop_cy,
        text_left,
        text_right,
    }
}

/// One scalar under a damped spring (`zeta` damping ratio, `omega` natural frequency).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spring {
    x: f32,
    v: f32,
}

impl Spring {
    fn new(x: f32) -> Self {
        Self { x, v: 0.0 }
    }

    fn snap(&mut self, x: f32) {
        self.x = x;
        self.v = 0.0;
    }

    fn settled(&self, target: f32, eps_x: f32, eps_v: f32) -> bool {
        (self.x - target).abs() < eps_x && self.v.abs() < eps_v
    }

    /// Semi-implicit Euler in ≤1/240 s substeps so frames match at 30, 60 and 120 fps.
    fn step(&mut self, target: f32, zeta: f32, omega: f32, dt: f32) {
        let dt = dt.clamp(0.0, 0.05);
        if dt <= 0.0 {
            return;
        }
        let steps = (dt * 240.0).ceil().max(1.0) as usize;
        let h = dt / steps as f32;
        for _ in 0..steps {
            let accel = -2.0 * zeta * omega * self.v - omega * omega * (self.x - target);
            self.v += accel * h;
            self.x += self.v * h;
        }
    }
}

fn approach(current: f32, target: f32, max_delta: f32) -> f32 {
    if current < target {
        (current + max_delta).min(target)
    } else {
        (current - max_delta).max(target)
    }
}

/// Shape + content motion.
///
/// Normal motion: the shape springs from the exact notch size to the open size (`expand`), while
/// content fades in over 100 ms. Closing fades content out first (70 ms) and then collapses the
/// shape with a critically damped spring, so a close is faster than an open and never overshoots.
/// Re-toggling mid-animation simply changes the spring target and the fade direction, continuing
/// from the current position/opacity with no jump.
///
/// Reduce Motion: no shape scaling; the fully open overlay and its content cross-fade in/out
/// (`fade`), the close fade shorter than the open fade.
#[derive(Clone, Copy, Debug, PartialEq)]
struct NotchMotion {
    expand: Spring,
    content: f32,
    collapsing: bool,
    reduce_motion: bool,
    fade: f32,
    was_reduce: bool,
}

impl Default for NotchMotion {
    fn default() -> Self {
        Self {
            expand: Spring::new(0.0),
            content: 0.0,
            collapsing: false,
            reduce_motion: false,
            fade: 0.0,
            was_reduce: false,
        }
    }
}

impl NotchMotion {
    fn step(&mut self, active: bool, reduce_motion: bool, dt: f32) {
        let dt = dt.clamp(0.0, 0.05);
        self.reduce_motion = reduce_motion;
        if reduce_motion {
            if !self.was_reduce {
                // Entering Reduce Motion mid-animation: pick up whatever is currently visible.
                self.fade = self.fade.max(self.expand.x.clamp(0.0, 1.0));
            }
            let rate = if active { 1.0 / REDUCE_FADE_IN_SECS } else { 1.0 / REDUCE_FADE_OUT_SECS };
            let target = if active { 1.0 } else { 0.0 };
            self.fade = approach(self.fade, target, dt * rate);
            self.expand.snap(if self.fade > 0.0 { 1.0 } else { 0.0 });
            self.content = self.fade;
            self.collapsing = false;
            self.was_reduce = true;
            return;
        }
        if self.was_reduce {
            // Leaving Reduce Motion: seed the spring from the current fade so nothing jumps.
            self.expand.snap(self.fade.clamp(0.0, 1.0));
            self.content = self.content.clamp(0.0, 1.0);
            self.fade = 0.0;
            self.was_reduce = false;
        }
        if active {
            self.collapsing = false;
            self.expand.step(1.0, OPEN_ZETA, OPEN_OMEGA, dt);
            self.content = (self.content + dt / CONTENT_FADE_IN_SECS).min(1.0);
        } else {
            let was_content = self.content;
            self.content = (self.content - dt / CLOSE_CONTENT_FADE_SECS).max(0.0);
            if self.content > 0.0 || was_content > 0.0 {
                // Content is fading first (including the frame it reaches zero); hold the shape
                // where it is and damp residual velocity. The collapse starts on the next frame.
                let hold = self.expand.x.clamp(-0.02, 1.02);
                self.expand.step(hold, 1.0, HOLD_OMEGA, dt);
                self.collapsing = false;
            } else {
                self.collapsing = true;
                self.expand.step(0.0, 1.0, CLOSE_OMEGA, dt);
                if self.expand.x < 0.0 || self.expand.settled(0.0, 0.0005, 0.005) {
                    self.expand.snap(0.0);
                }
            }
        }
    }

    fn snap(&mut self, active: bool) {
        if self.reduce_motion {
            self.fade = if active { 1.0 } else { 0.0 };
            self.expand.snap(if active { 1.0 } else { 0.0 });
            self.content = self.fade;
            self.collapsing = false;
            return;
        }
        self.fade = 0.0;
        self.was_reduce = false;
        if active {
            self.expand.snap(1.0);
            self.content = 1.0;
            self.collapsing = false;
        } else {
            self.expand.snap(0.0);
            self.content = 0.0;
            self.collapsing = false;
        }
    }

    fn settled(&self, active: bool) -> bool {
        if self.reduce_motion {
            let target = if active { 1.0 } else { 0.0 };
            return (self.fade - target).abs() < 0.001;
        }
        if active {
            self.expand.settled(1.0, 0.001, 0.01) && self.content >= 1.0
        } else {
            self.content <= 0.0 && self.collapsing && self.expand.settled(0.0, 0.001, 0.01)
        }
    }

    /// Shape geometry progress in 0..=1.02 (spring x; Reduce Motion uses the full shape whenever
    /// the fade is non-zero and nothing when it has faded out).
    fn shape_open(&self) -> f32 {
        if self.reduce_motion {
            if self.fade > 0.0 { 1.0 } else { 0.0 }
        } else {
            self.expand.x.clamp(-0.02, 1.02)
        }
    }

    /// Opacity of the expanded shape (1 outside Reduce Motion; the cross-fade value inside it).
    fn shape_alpha(&self) -> f32 {
        if self.reduce_motion { self.fade.clamp(0.0, 1.0) } else { 1.0 }
    }

    /// Opacity of the content row (fade-in / fade-out, or the Reduce Motion cross-fade).
    fn content_alpha(&self) -> f32 {
        if self.reduce_motion { self.fade.clamp(0.0, 1.0) } else { self.content.clamp(0.0, 1.0) }
    }

    /// True when a floating (notchless) overlay should hide its window at rest.
    fn hidden(&self) -> bool {
        if self.reduce_motion { self.fade <= 0.001 } else { self.expand.x <= 0.002 }
    }
}

/// Exact point test against the notch shape in shape-local points: the top corners follow the
/// same concave quadratic flare as [`notch_shape_path`], the bottom corners are convex arcs.
fn shape_contains_local(lx: f32, ly: f32, w: f32, h: f32, top_r: f32, bottom_r: f32) -> bool {
    if w <= 0.0 || h <= 0.0 {
        return false;
    }
    if lx < 0.0 || ly < 0.0 || lx > w || ly > h {
        return false;
    }
    let tr = top_r.max(0.0).min(w * 0.45).min(h * 0.9);
    if tr > 0.0 && ly < tr {
        let s = (ly / tr).clamp(0.0, 1.0).sqrt();
        let flare = tr * (2.0 * s - s * s);
        if lx < flare || lx > w - flare {
            return false;
        }
    }
    let br = bottom_r.max(0.0).min((w - 2.0 * tr).max(0.0) * 0.5).min((h - tr).max(0.0));
    if br > 0.0 && ly > h - br {
        let dy = ly - (h - br);
        if lx < br && (lx - br) * (lx - br) + dy * dy > br * br {
            return false;
        }
        if lx > w - br && (lx - (w - br)) * (lx - (w - br)) + dy * dy > br * br {
            return false;
        }
    }
    true
}

/// Window-point hit test against the current shape (window coordinates, top-left origin).
fn shape_contains(layout: &NotchLayout, px: f32, py: f32) -> bool {
    shape_contains_local(
        px - layout.x,
        py - layout.y,
        layout.w,
        layout.h,
        layout.top_r,
        layout.bottom_r,
    )
}

/// Screen-edge state for macOS `hitTest:` / Windows `WM_NCHITTEST`: transparent pixels outside the
/// painted shape must not swallow clicks meant for windows underneath.
#[derive(Clone, Copy, Debug, Default)]
struct ShapeHit {
    active: bool,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    top_r: f32,
    bottom_r: f32,
}

static SHAPE_HIT: parking_lot::Mutex<ShapeHit> = parking_lot::Mutex::new(ShapeHit {
    active: false,
    x: 0.0,
    y: 0.0,
    w: 0.0,
    h: 0.0,
    top_r: 0.0,
    bottom_r: 0.0,
});

fn hit_region_is_active(expanded: bool, content_alpha: f32, layout: &NotchLayout) -> bool {
    expanded && content_alpha > 0.05 && layout.w > 1.0 && layout.h > 1.0
}

fn publish_hit(active: bool, layout: &NotchLayout) {
    let tr = layout.top_r.max(0.0).min(layout.w * 0.45).min(layout.h * 0.9);
    let br = layout.bottom_r.max(0.0).min((layout.w - 2.0 * tr).max(0.0) * 0.5).min((layout.h - tr).max(0.0));
    *SHAPE_HIT.lock() = ShapeHit {
        active,
        x: layout.x,
        y: layout.y,
        w: layout.w,
        h: layout.h,
        top_r: tr,
        bottom_r: br,
    };
}

fn hit_allows_point(hit: &ShapeHit, x_pt: f32, y_pt: f32) -> bool {
    if !hit.active {
        return false;
    }
    shape_contains_local(x_pt - hit.x, y_pt - hit.y, hit.w, hit.h, hit.top_r, hit.bottom_r)
}

/// Whether a click at window-local top-left point `(x_pt, y_pt)` lands on the painted shape.
fn hit_allows_click(x_pt: f32, y_pt: f32) -> bool {
    hit_allows_point(&SHAPE_HIT.lock(), x_pt, y_pt)
}

fn stop_text_width(medium: Option<&Font>) -> f32 {
    measure_text(STOP_TEXT, STOP_TEXT_PX, medium)
}

/// Generous hit box around the hover-only Stop label (window coordinates).
fn stop_hit_box(layout: &NotchLayout, medium: Option<&Font>) -> (f32, f32, f32, f32) {
    let text_w = stop_text_width(medium);
    let left = layout.stop_right - text_w;
    let pad_h = 8.0 * layout.size + 1.0;
    let half_h = 12.0 * layout.size;
    (left - pad_h, layout.stop_cy - half_h, layout.stop_right + pad_h, layout.stop_cy + half_h)
}

fn hit_test(
    layout: &NotchLayout,
    px: f32,
    py: f32,
    stop_active: bool,
    medium: Option<&Font>,
) -> NotchHit {
    if !shape_contains(layout, px, py) {
        return NotchHit::None;
    }
    if stop_active {
        let (x0, y0, x1, y1) = stop_hit_box(layout, medium);
        if px >= x0 && px <= x1 && py >= y0 && py <= y1 {
            return NotchHit::Stop;
        }
    }
    NotchHit::Shape
}

/// What the five bars show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WaveMode {
    /// Listening / speaking: bars react to the live microphone level.
    Live,
    /// Thinking / acting / starting: a subtle staggered pulse travels across the same bars.
    Pulse,
    /// Output hold and other quiet moments: a calm resting breath.
    Rest,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct NotchVisual {
    mode: WaveMode,
    seconds: f32,
    stop_active: bool,
}

/// Maps the voice engine's 16 microphone bins to the overlay's 5 bars using the peak of each
/// contiguous band (3,3,3,3,4 bins), so a loud band always shows even if neighbours are quiet.
fn wave_bar_levels(levels: &[f32; 16]) -> [f32; 5] {
    let bands = [(0usize, 3usize), (3, 6), (6, 9), (9, 12), (12, 16)];
    let mut out = [0.0f32; 5];
    for (i, (a, b)) in bands.into_iter().enumerate() {
        out[i] = levels[a..b].iter().copied().fold(0.0f32, f32::max).clamp(0.0, 1.0);
    }
    out
}

/// Height of one bar in base points at 100% size (multiply by the layout's size scale).
fn wave_bar_height(mode: WaveMode, bar: usize, levels: &[f32; 16], sec: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let u = bar as f32 / (WAVE_BARS - 1) as f32;
    let i = bar as f32;
    match mode {
        WaveMode::Live => {
            let mic = wave_bar_levels(levels)[bar];
            let bell = 0.72 + 0.28 * (u * PI).sin();
            let ambient = 0.35 * (0.5 + 0.5 * (TAU * (sec / 2.4 + i * 0.11)).sin());
            WAVE_MIN_H + mic * bell * (WAVE_MAX_H - WAVE_MIN_H - 0.4) + ambient
        }
        WaveMode::Pulse => {
            let p = 0.5 + 0.5 * (TAU * (sec / 1.6) - i * 0.62).sin();
            let bell = 0.55 + 0.45 * (u * PI).sin();
            WAVE_PULSE_MIN_H + bell * p * (WAVE_PULSE_MAX_H - WAVE_PULSE_MIN_H)
        }
        WaveMode::Rest => {
            let p = 0.5 + 0.5 * (TAU * (sec / 3.2 + i * 0.13)).sin();
            let bell = 0.6 + 0.4 * (u * PI).sin();
            WAVE_REST_MIN_H + bell * p * (WAVE_REST_MAX_H - WAVE_REST_MIN_H)
        }
    }
}

/// What the single-line text slot shows, in priority order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SlotKind {
    /// Nothing: the row stays minimal (fox + bars only).
    Empty,
    /// Live spoken words or the recognised goal while a task starts: tail-truncated.
    Speech,
    /// Rashy's streaming or final reply: head-truncated.
    Reply,
    /// Finished with no text to show: the word "Done".
    Done,
}

/// One frame's slot content: the raw single-line source text (normalised and truncated to the
/// painted slot width at paint time) and which rule it follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct SlotContent<'a> {
    kind: SlotKind,
    text: &'a str,
}

impl<'a> SlotContent<'a> {
    const EMPTY: Self = Self { kind: SlotKind::Empty, text: "" };
}

/// Signals that choose the slot content. Priority: live speech > reply > "Done".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SlotSignals<'a> {
    /// Microphone is listening and `partial` is the live transcript so far.
    listening: bool,
    partial: &'a str,
    /// A task is running; `fallback` (the recognised goal/utterance) shows until a reply arrives.
    running: bool,
    fallback: &'a str,
    /// Fresh reply text (`output_text` within its hold) or a streaming draft.
    reply: Option<&'a str>,
    /// A run finished and the 3 s "Done" window is running with nothing else to show.
    done: bool,
}

fn select_slot<'a>(s: SlotSignals<'a>) -> SlotContent<'a> {
    let partial = s.partial.trim();
    if s.listening && !partial.is_empty() {
        return SlotContent { kind: SlotKind::Speech, text: partial };
    }
    if let Some(reply) = s.reply.map(str::trim).filter(|r| !r.is_empty()) {
        return SlotContent { kind: SlotKind::Reply, text: reply };
    }
    let fallback = s.fallback.trim();
    if s.running && !fallback.is_empty() {
        return SlotContent { kind: SlotKind::Speech, text: fallback };
    }
    if s.done && !s.running && !s.listening {
        return SlotContent { kind: SlotKind::Done, text: DONE_TEXT };
    }
    SlotContent::EMPTY
}

/// Per-frame values shared by the painter and hit tests. `px_scale` is backing pixels per point.
#[derive(Clone, Copy, Debug, PartialEq)]
struct NotchFrame<'a> {
    /// Shape geometry progress: 0 = exact hardware notch (or slim floating pill), 1 = open.
    open: f32,
    /// Opacity of the expanded shape (1 except during a Reduce Motion cross-fade).
    shape_alpha: f32,
    /// Opacity of the fox/waveform/Stop row.
    content_alpha: f32,
    /// Hover reveal of the Stop button (0 hidden .. 1 shown).
    stop_alpha: f32,
    stop_hovered: bool,
    visual: NotchVisual,
    wave: [f32; 16],
    size_pct: u8,
    px_scale: f32,
    metrics: NotchMetrics,
    /// Text in the single-line slot between the fox and the waveform.
    slot: SlotContent<'a>,
}

/// Live signals that call the notch out of its hidden rest state. With none active the notch
/// shows only the hardware notch shape: no fox, no waveform, no hover affordance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct NotchUse {
    listening: bool,
    speaking: bool,
    running: bool,
    output_active: bool,
    /// The reply hold is still counting down to hide itself.
    output_timer: bool,
    cli_booting: bool,
    mic_feedback: bool,
    /// A finished task is still inside its 3 s "Done" window.
    done: bool,
}

fn notch_in_use(use_: NotchUse) -> bool {
    use_.listening
        || use_.speaking
        || use_.running
        || use_.output_active
        || use_.cli_booting
        || use_.mic_feedback
        || use_.done
}

/// Tracks the short post-task window before the notch folds back into the notch: "Done" for 3 s
/// when a task finishes, replaced by a reply (held 3 s after it stops updating) or by the person
/// starting to speak again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FinishHold {
    /// A run has been observed active and its finish has not been accounted for yet.
    run_active: bool,
    /// The run ended while listening / a CLI was still booting; wait for quiet to start "Done".
    pending: bool,
    /// End of the 3 s Done window (set once the finished state is reached).
    until: Option<Instant>,
    /// A reply was shown after finishing: after its 3 s hold the notch hides without "Done".
    reply_shown: bool,
    /// The person started speaking during the Done window, taking the slot over from "Done".
    spoke: bool,
}

impl FinishHold {
    /// Advance the completion state machine for one tick. Returns whether the Done window is
    /// still running at `now`.
    fn step(&mut self, now: Instant, running: bool, listening: bool, cli_booting: bool) -> bool {
        if running {
            *self = FinishHold { run_active: true, ..Self::default() };
        } else if self.run_active {
            self.run_active = false;
            self.pending = true;
        }
        if self.pending && !listening && !cli_booting {
            self.pending = false;
            self.until = Some(now + DONE_HOLD);
            self.reply_shown = false;
            self.spoke = false;
        }
        self.hold_active(now)
    }

    fn hold_active(&self, now: Instant) -> bool {
        self.until.is_some_and(|end| now < end)
    }

    /// "Done" is shown only once the finished state is reached, during the 3 s window, and only
    /// when neither a reply nor live speech has taken the slot over.
    fn done_due(&self, now: Instant, running: bool, listening: bool, cli_booting: bool) -> bool {
        self.hold_active(now)
            && !self.reply_shown
            && !self.spoke
            && !running
            && !listening
            && !cli_booting
    }

    /// Records a fresh reply shown after finishing: it replaces "Done" and keeps the notch for
    /// its own 3 s window, after which the notch hides instead of showing "Done".
    fn observe_reply(&mut self, now: Instant, fresh: bool) {
        if fresh && self.hold_active(now) {
            self.reply_shown = true;
        }
    }

    /// Records the person starting to speak during the Done window: the spoken words take the
    /// slot over and "Done" does not flash back once they stop.
    fn observe_speech(&mut self, now: Instant, speaking: bool) {
        if speaking && !self.reply_shown && self.hold_active(now) {
            self.spoke = true;
        }
    }
}

/// Whether the animation timer keeps running once the springs have settled. While the notch is
/// in use the bars animate, so it keeps ticking; once it has settled back into its hidden rest
/// state nothing is shown and the timer stops completely.
fn notch_timer_should_run(use_: NotchUse) -> bool {
    notch_in_use(use_)
}

struct NotchWindowState {
    shared: Arc<NotchShared>,
    font_regular: Option<&'static Font>,
    font_medium: Option<&'static Font>,
    /// Target state: true while anything is in use (the notch should be open).
    expanded: bool,
    motion: NotchMotion,
    /// Last pointer position in window points (top-left origin), if inside the window.
    pointer: Option<(f32, f32)>,
    pointer_inside: bool,
    hovered_stop: bool,
    /// Hover reveal of the Stop button (0..1).
    stop_vis: f32,
    dismissed_output_at: Option<Instant>,
    /// Post-task hold state: "Done" for 3 s, or a reply for 3 s after it stops updating.
    finish: FinishHold,
    animation_origin: Instant,
    mic_until: Option<Instant>,
    last_tick: Instant,
    /// Backing pixels per logical point.
    scale: f32,
    reduce_motion: bool,
    /// Screen / notch measurements from the platform host.
    metrics: NotchMetrics,
    #[cfg(windows)]
    last_screen_w: i32,
    wave: [f32; 16],
    timer_running: bool,
    /// Interval between animation frames while the timer is running (`ACTIVE_FRAME`).
    frame_gap: Duration,
    #[cfg(windows)]
    timer_ms: u32,
    /// When the reply last written on the screen was published.
    #[cfg(target_os = "macos")]
    caption: Option<Instant>,
    /// How much of an unfinished answer has been sent to the screen.
    #[cfg(target_os = "macos")]
    drafted: usize,
}

static NOTCH_STATE: OnceLock<Arc<parking_lot::Mutex<Option<NotchWindowState>>>> = OnceLock::new();

fn state_slot() -> &'static Arc<parking_lot::Mutex<Option<NotchWindowState>>> {
    NOTCH_STATE.get_or_init(|| Arc::new(parking_lot::Mutex::new(None)))
}

fn rashy_logo_pixmap() -> &'static Pixmap {
    static LOGO: OnceLock<Pixmap> = OnceLock::new();
    LOGO.get_or_init(|| {
        let raw = include_bytes!(concat!(env!("OUT_DIR"), "/logo.rgba"));
        let mut pix = Pixmap::new(256, 256).expect("256x256 logo pixmap");
        let dst = pix.data_mut();
        // Convert straight RGBA (from build.rs) -> premultiplied RGBA (required by tiny_skia!)
        for (s, d) in raw.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            let a = s[3] as u16;
            d[0] = ((s[0] as u16 * a + 127) / 255) as u8;
            d[1] = ((s[1] as u16 * a + 127) / 255) as u8;
            d[2] = ((s[2] as u16 * a + 127) / 255) as u8;
            d[3] = s[3];
        }
        pix
    })
}

/// Spawns the minimal notch overlay on a dedicated UI thread. The window stays at its fixed
/// maximum size, anchored top-centre, and only the shape painted inside it animates.
pub fn spawn_dynamic_notch(shared: Arc<NotchShared>) -> Result<()> {
    *state_slot().lock() = Some(NotchWindowState {
        shared: Arc::clone(&shared),
        font_regular: geist(false),
        font_medium: geist(true),
        expanded: false,
        motion: NotchMotion::default(),
        pointer: None,
        pointer_inside: false,
        hovered_stop: false,
        stop_vis: 0.0,
        dismissed_output_at: None,
        finish: FinishHold::default(),
        animation_origin: Instant::now(),
        mic_until: None,
        last_tick: Instant::now(),
        scale: 1.0,
        reduce_motion: false,
        metrics: NotchMetrics::fallback(),
        #[cfg(windows)]
        last_screen_w: 0,
        wave: [0.0; 16],
        timer_running: false,
        frame_gap: ACTIVE_FRAME,
        #[cfg(windows)]
        timer_ms: 16,
        #[cfg(target_os = "macos")]
        caption: None,
        #[cfg(target_os = "macos")]
        drafted: 0,
    });

    std::thread::Builder::new()
        .name("rashy-dynamic-notch".into())
        .spawn(move || {
            if let Err(e) = run_notch_window(shared) {
                tracing::warn!("Dynamic Notch thread exited: {e:#}");
            }
        })?;
    Ok(())
}

/// What a phase of the global hold-to-talk key does to the microphone.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoldVoiceStep {
    Start,
    Stop,
}

/// The voice key is press-and-hold: key-down starts listening, key-up stops it. The voice worker
/// flushes the utterance in progress on stop, so the spoken words still become the task or steer.
#[cfg(target_os = "macos")]
fn hold_voice_step(phase: rune::ShortcutPhase) -> HoldVoiceStep {
    match phase {
        rune::ShortcutPhase::Pressed => HoldVoiceStep::Start,
        rune::ShortcutPhase::Released => HoldVoiceStep::Stop,
    }
}

fn start_listening(st: &mut NotchWindowState) {
    if !st.shared.voice.is_listening() {
        st.shared.voice.start_listening();
        // DIVE2 §1: Trigger concurrent UIA, readiness, and network preparation on mic activation!
        st.shared.hub.send(rashy_core::SteerEvent::prepare_session(""));
    }
    st.mic_until = Some(Instant::now() + MIC_PULSE);
    st.last_tick = Instant::now();
}

fn stop_listening(st: &mut NotchWindowState) {
    if st.shared.voice.is_listening() {
        st.shared.voice.stop_listening();
    }
    st.mic_until = Some(Instant::now() + MIC_PULSE);
    st.last_tick = Instant::now();
}

fn toggle_mic(hwnd: Window) {
    if let Some(st) = state_slot().lock().as_mut() {
        if st.shared.voice.is_listening() {
            stop_listening(st);
        } else {
            start_listening(st);
        }
        ensure_timer(hwnd, st, true);
    }
}

/// Global voice key: key-down starts listening, key-up stops listening and flushes the words.
#[cfg(target_os = "macos")]
fn hold_mic(hwnd: Window, phase: rune::ShortcutPhase) {
    if let Some(st) = state_slot().lock().as_mut() {
        match hold_voice_step(phase) {
            HoldVoiceStep::Start => start_listening(st),
            HoldVoiceStep::Stop => stop_listening(st),
        }
        ensure_timer(hwnd, st, true);
    }
}

fn trigger_dive_lens_point(hwnd: Window) {
    let Some((x, y)) = rashy_cursor::cursor_pos() else { return };
    if let Some(st) = state_slot().lock().as_mut() {
        let rev = LENS_REV.fetch_add(1, Ordering::Relaxed);
        let sel = st.shared.harness.lens.append_gesture(
            rashy_cursor::LensGesture::Point { x, y },
            rashy_cursor::LensMode::ShowMe,
            rev,
        );
        let _ = sel.show_preview();
        st.shared
            .harness
            .set_status_text("Dive Lens pinned · ask or act (Esc to clear)");
        st.shared
            .hub
            .send(rashy_core::SteerEvent::prepare_session(""));
        if !st.shared.voice.is_listening() && st.shared.voice.ui_state().ready {
            st.shared.voice.start_listening();
        }
        st.last_tick = Instant::now();
        ensure_timer(hwnd, st, true);
    }
}

/// The agent's status as the notch shows it. A reply written on the screen doesn't hold the notch
/// open and its streaming draft stays off the notch too (the caption overlay handles it instead).
fn live_status(st: &NotchWindowState) -> LiveStatus {
    let mut live = st.shared.harness.status();
    if st.shared.config.read().shows_answers_on_screen() {
        live.output_updated_at = None;
        live.draft_text.clear();
    }
    live
}

/// Writes each reply on the screen as it arrives, and clears it when the next task starts.
#[cfg(target_os = "macos")]
fn update_caption(st: &mut NotchWindowState) {
    let live = st.shared.harness.status();
    let on = st.shared.config.read().shows_answers_on_screen();
    let draft = live.draft_text.trim();
    if on && !draft.is_empty() {
        if draft.len() != st.drafted {
            st.drafted = draft.len();
            rashy_cursor::stream_caption(draft);
        }
        return;
    }
    let text = live.output_text.trim();
    let latest = live.output_updated_at.filter(|_| on && !text.is_empty() && !live.output_quiet);
    if latest == st.caption && st.drafted == 0 {
        return;
    }
    // A draft that ends without a new reply was withdrawn, so it is cleared.
    let new = latest.filter(|_| latest != st.caption);
    (st.caption, st.drafted) = (latest, 0);
    match new {
        Some(_) => rashy_cursor::show_caption(text, rashy_cursor::reading_time(text)),
        None => rashy_cursor::clear_caption(),
    }
}

/// A reply holds the notch open for 3 s after it was published; hovering inside the open notch
/// keeps it visible until the pointer leaves.
fn output_hold_fresh_at(
    output_text: &str,
    output_updated_at: Option<Instant>,
    dismissed_at: Option<Instant>,
    hovering_open: bool,
    now: Instant,
) -> bool {
    output_updated_at.is_some_and(|at| {
        dismissed_at != Some(at)
            && !output_text.trim().is_empty()
            && (hovering_open || now.saturating_duration_since(at) < DONE_HOLD)
    })
}

/// Returns `frame` with the slot set to `kind`/`text` (used by previews and tests).
fn with_slot<'a>(mut frame: NotchFrame<'a>, kind: SlotKind, text: &'a str) -> NotchFrame<'a> {
    frame.slot = SlotContent { kind, text };
    frame
}

/// Picks the text shown in the single-line notch slot from the current voice + agent state.
fn frame_slot<'a>(
    voice: &'a VoiceUiState,
    live: &'a LiveStatus,
    listening: bool,
    output_active: bool,
    done: bool,
) -> SlotContent<'a> {
    let reply = if output_active {
        Some(live.output_text.as_str())
    } else if live.running && !live.draft_text.trim().is_empty() {
        // Streaming answer text before the final reply is published.
        Some(live.draft_text.as_str())
    } else {
        None
    };
    let fallback = if !live.goal.trim().is_empty() { live.goal.as_str() } else { voice.last_heard.as_str() };
    select_slot(SlotSignals {
        listening,
        partial: &voice.partial_transcript,
        running: live.running,
        fallback,
        reply,
        done,
    })
}

fn current_layout(st: &NotchWindowState) -> NotchLayout {
    let size_pct = st.shared.config.read().notch_scale_percent();
    notch_layout(st.metrics, st.motion.shape_open(), size_pct)
}

fn stop_is_active(running: bool, listening: bool, speaking: bool) -> bool {
    running || listening || speaking
}

fn refresh_hover(st: &mut NotchWindowState) {
    let live = live_status(st);
    let listening = st.shared.voice.is_listening();
    let stop_active = stop_is_active(live.running, listening, false);
    let layout = current_layout(st);
    let inside = st.expanded
        && st.pointer.is_some_and(|(x, y)| shape_contains(&layout, x, y));
    let over_stop = if inside && stop_active {
        let (x0, y0, x1, y1) = stop_hit_box(&layout, st.font_medium);
        st.pointer.is_some_and(|(x, y)| x >= x0 && x <= x1 && y >= y0 && y <= y1)
    } else {
        false
    };
    st.pointer_inside = inside;
    st.hovered_stop = over_stop;
}

/// Updates the stored pointer position (window points) and recomputes hover state.
fn pointer_moved(st: &mut NotchWindowState, x: f32, y: f32) {
    st.pointer = Some((x, y));
    refresh_hover(st);
}

fn pointer_left(st: &mut NotchWindowState) {
    st.pointer = None;
    st.pointer_inside = false;
    st.hovered_stop = false;
}

fn handle_notch_click(hwnd: Window, x: f32, y: f32) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    // The hidden rest state is inert: clicks pass through until the overlay is open.
    if !st.expanded {
        return;
    }
    let live = live_status(st);
    let listening = st.shared.voice.is_listening();
    let stop_active = stop_is_active(live.running, listening, false);
    let layout = current_layout(st);
    match hit_test(&layout, x, y, stop_active, st.font_medium) {
        NotchHit::Stop => {
            let _ = rashy_cursor::emergency_release_all_inputs();
            st.shared.hub.request_cancel();
            st.shared.voice.stop_listening();
            st.shared.harness.lens.clear();
            st.hovered_stop = false;
            st.dismissed_output_at = live.output_updated_at;
            st.last_tick = Instant::now();
            ensure_timer(hwnd, st, true);
            drop(guard);
            render_and_present(hwnd);
        }
        NotchHit::Shape => {
            // Clicking the shape toggles the microphone when no task is running, matching the
            // tray icon and the old pill click.
            if !live.running {
                drop(guard);
                toggle_mic(hwnd);
            }
        }
        NotchHit::None => {}
    }
}

fn tick_notch_animation(hwnd: Window) {
    {
        let mut guard = state_slot().lock();
        let Some(st) = guard.as_mut() else { return };
        let dt = st.last_tick.elapsed().as_secs_f32().min(0.05);
        let now = Instant::now();
        st.last_tick = now;
        let voice = st.shared.voice.ui_state();
        #[cfg(target_os = "macos")]
        update_caption(st);
        let live = live_status(st);
        if live.running
            && !rashy_cursor::is_synthetic_escape_active()
            && escape_down()
        {
            let _ = rashy_cursor::emergency_release_all_inputs();
            st.shared.harness.lens.clear();
            st.shared.hub.request_cancel();
        }
        let listening = st.shared.voice.is_listening();
        let active_provider = st.shared.config.read().provider.clone();
        let cli_startup = st.shared
            .harness
            .providers
            .startup_status_for(&active_provider);
        let cli_booting = cli_startup.is_some() || live.activity == Activity::StartingCli;
        let hovering_open = st.pointer_inside && st.expanded;
        let output_active = output_hold_fresh_at(
            &live.output_text,
            live.output_updated_at,
            st.dismissed_output_at,
            hovering_open,
            now,
        );
        // Post-task hold: "Done" for 3 s once the run has finished, unless a reply is shown (then
        // the reply keeps the notch for 3 s after it stops updating) or the person speaks again.
        let done_hold = st.finish.step(now, live.running, listening, cli_booting);
        st.finish.observe_reply(now, done_hold && !live.running && output_active);
        st.finish.observe_speech(
            now,
            done_hold && listening && !voice.partial_transcript.trim().is_empty(),
        );
        let done = st.finish.done_due(now, live.running, listening, cli_booting);
        let speaking = listening
            && (!voice.partial_transcript.trim().is_empty()
                || voice.rms_level > 0.014
                || st.wave.iter().any(|&v| v > 0.18));
        let mic_feedback = st.mic_until.is_some_and(|end| now < end);
        let use_state = NotchUse {
            listening,
            speaking,
            running: live.running,
            output_active,
            output_timer: output_active,
            cli_booting,
            mic_feedback,
            done,
        };
        st.expanded = notch_in_use(use_state);
        st.motion.step(st.expanded, st.reduce_motion, dt);

        // Pointer hover on the open shape reveals Stop; recomputed against the animated shape.
        let stop_active = stop_is_active(live.running, listening, speaking);
        let layout = current_layout(st);
        let inside = st.expanded
            && st.pointer.is_some_and(|(x, y)| shape_contains(&layout, x, y));
        let over_stop = if inside && stop_active {
            let (x0, y0, x1, y1) = stop_hit_box(&layout, st.font_medium);
            st.pointer.is_some_and(|(x, y)| x >= x0 && x <= x1 && y >= y0 && y <= y1)
        } else {
            false
        };
        st.pointer_inside = inside;
        st.hovered_stop = over_stop;
        let stop_target = if inside && stop_active { 1.0 } else { 0.0 };
        let stop_secs = if stop_target > 0.5 { STOP_FADE_IN_SECS } else { STOP_FADE_OUT_SECS };
        st.stop_vis = approach(st.stop_vis, stop_target, dt / stop_secs);

        for (bar, level) in st.wave.iter_mut().zip(voice.waveform) {
            *bar += (level - *bar) * (1.0 - (-22.0 * dt).exp());
        }

        let motion_settled = st.motion.settled(st.expanded);
        let stop_settled = (st.stop_vis - stop_target).abs() < 0.002;
        st.frame_gap = ACTIVE_FRAME;
        if motion_settled && stop_settled {
            st.motion.snap(st.expanded);
            st.stop_vis = stop_target;
            if notch_timer_should_run(use_state) {
                ensure_timer(hwnd, st, true);
            } else {
                ensure_timer(hwnd, st, false);
            }
        } else {
            ensure_timer(hwnd, st, true);
        }
    }
    render_and_present(hwnd);
}

fn render_and_present(hwnd: Window) {
    let mut guard = state_slot().lock();
    let Some(st) = guard.as_mut() else { return };
    // Presenting would show the window again. The animation tick still runs while hidden,
    // because it is also what watches for Esc during a task.
    if st.shared.config.read().hide_notch {
        pointer_left(st);
        publish_hit(false, &current_layout(st));
        drop(guard);
        hide(hwnd);
        return;
    }
    // A notchless display has no hardware notch to rest in: hide the floating panel at rest.
    if !st.metrics.has_notch && st.motion.hidden() {
        pointer_left(st);
        publish_hit(false, &current_layout(st));
        drop(guard);
        hide(hwnd);
        return;
    }
    let voice = st.shared.voice.ui_state();
    let live = live_status(st);
    let listening = st.shared.voice.is_listening();
    let active_provider = st.shared.config.read().provider.clone();
    let cli_startup = st.shared
        .harness
        .providers
        .startup_status_for(&active_provider)
        .or_else(|| voice.reloading.then(|| "Loading speech model…".to_string()));
    let cli_booting = cli_startup.is_some() || live.activity == Activity::StartingCli;
    let now = Instant::now();
    let hovering_open = st.pointer_inside && st.expanded;
    let output_active = output_hold_fresh_at(
        &live.output_text,
        live.output_updated_at,
        st.dismissed_output_at,
        hovering_open,
        now,
    );
    let done = st.finish.done_due(now, live.running, listening, cli_booting);
    let slot = frame_slot(&voice, &live, listening, output_active, done);
    let speaking = listening
        && (!voice.partial_transcript.trim().is_empty()
            || voice.rms_level > 0.014
            || st.wave.iter().any(|&v| v > 0.18));
    let stop_active = stop_is_active(live.running, listening, speaking);
    let mode = if listening || speaking {
        WaveMode::Live
    } else if live.running || cli_booting || stop_active {
        WaveMode::Pulse
    } else {
        WaveMode::Rest
    };
    let size_pct = st.shared.config.read().notch_scale_percent();
    let open = st.motion.shape_open();
    let layout = notch_layout(st.metrics, open, size_pct);
    let frame = NotchFrame {
        open,
        shape_alpha: st.motion.shape_alpha(),
        content_alpha: st.motion.content_alpha(),
        stop_alpha: st.stop_vis,
        stop_hovered: st.hovered_stop,
        visual: NotchVisual {
            mode,
            seconds: st.animation_origin.elapsed().as_secs_f32() % 60.0,
            stop_active,
        },
        wave: st.wave,
        size_pct,
        px_scale: st.scale,
        metrics: st.metrics,
        slot,
    };
    let hit_active = hit_region_is_active(st.expanded, frame.content_alpha, &layout);
    publish_hit(hit_active, &layout);
    if let Some(pixmap) = paint_notch(&frame, st.font_regular, st.font_medium) {
        present(hwnd, &pixmap, st.scale);
    }
}

/// DynamicNotchKit's `NotchShape`: concave top quad curves flaring out from the notch (control
/// points sit at the rect's top corners), straight sides and convex rounded bottom corners.
fn notch_shape_path(w: f32, h: f32, top_r: f32, bottom_r: f32) -> Option<tiny_skia::Path> {
    let tr = top_r.max(0.0).min(w * 0.45).min(h * 0.9);
    let br = bottom_r.max(0.0).min((w - 2.0 * tr).max(0.0) * 0.5).min((h - tr).max(0.0));
    let mut pb = PathBuilder::new();
    pb.move_to(0.0, 0.0);
    pb.quad_to(tr, 0.0, tr, tr);
    pb.line_to(tr, h - br);
    pb.quad_to(tr, h, tr + br, h);
    pb.line_to(w - tr - br, h);
    pb.quad_to(w - tr, h, w - tr, h - br);
    pb.line_to(w - tr, tr);
    pb.quad_to(w - tr, 0.0, w, 0.0);
    pb.close();
    pb.finish()
}

/// Alpha mask of a shape (in destination pixel space, using `transform`), used to clip content to
/// the animated shape while it grows or fades.
fn shape_mask(shape: &tiny_skia::Path, w_px: u32, h_px: u32, transform: Transform) -> Option<tiny_skia::Mask> {
    let mut mask_pix = Pixmap::new(w_px, h_px)?;
    let mut paint = Paint::default();
    paint.set_color(Color::WHITE);
    paint.anti_alias = true;
    mask_pix.fill_path(shape, &paint, FillRule::Winding, transform, None);
    Some(tiny_skia::Mask::from_pixmap(mask_pix.as_ref(), tiny_skia::MaskType::Alpha))
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = r.max(0.0).min(w * 0.5).min(h * 0.5);
    if r <= 0.001 {
        return tiny_skia::Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

fn paint_fox_and_wave(
    pix: &mut Pixmap,
    layout: &NotchLayout,
    frame: &NotchFrame<'_>,
    px_scale: f32,
    paint: &mut Paint,
) {
    let logo_px = layout.fox_size * px_scale;
    let logo_scale = logo_px / 256.0;
    pix.draw_pixmap(
        0,
        0,
        rashy_logo_pixmap().as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bicubic,
            ..Default::default()
        },
        Transform::from_row(
            logo_scale,
            0.0,
            0.0,
            logo_scale,
            layout.fox_x * px_scale,
            layout.fox_y * px_scale,
        ),
        None,
    );
    let transform = Transform::from_scale(px_scale, px_scale);
    for i in 0..WAVE_BARS {
        let h = wave_bar_height(frame.visual.mode, i, &frame.wave, frame.visual.seconds).max(0.0) * layout.size;
        let bx = layout.wave_x + i as f32 * (layout.bar_w + layout.bar_gap);
        let by = layout.wave_cy - h * 0.5;
        paint.set_color(Color::from_rgba8(255, 255, 255, 255));
        if let Some(bar) = rounded_rect(bx, by, layout.bar_w, h, layout.bar_w * 0.5) {
            pix.fill_path(&bar, paint, FillRule::Winding, transform, None);
        }
    }
}

fn stop_pill_bounds(layout: &NotchLayout, medium: Option<&Font>) -> (f32, f32, f32, f32) {
    let text_w = stop_text_width(medium);
    let left = layout.stop_right - text_w;
    let pad = 7.0 * layout.size;
    (left - pad, layout.stop_cy - 10.5, text_w + pad * 2.0, 21.0)
}

/// Horizontal bounds of the single-line text slot in window coordinates: between the fox and the
/// waveform with the same size-scaled gap on each side. While the hover Stop is visible the right
/// edge stops one gap before the Stop pill (which also clears the Stop label) so they never overlap.
fn text_slot_bounds(layout: &NotchLayout, stop_visible: bool, medium: Option<&Font>) -> (f32, f32) {
    let gap = SLOT_GAP * layout.size;
    let left = layout.text_left;
    let mut right = layout.text_right;
    if stop_visible {
        let (pill_left, _, _, _) = stop_pill_bounds(layout, medium);
        let stop_text_left = layout.stop_right - stop_text_width(medium);
        right = right.min(pill_left.min(stop_text_left) - gap);
    }
    (left, right.max(left))
}

/// Text size of the slot in logical points (12.5 pt at 100%, scaling with the Size slider).
fn slot_text_px(layout: &NotchLayout) -> f32 {
    SLOT_TEXT_PX * layout.size
}

/// Baseline of the single-line slot, centred on `row_cy`.
fn slot_baseline(layout: &NotchLayout) -> f32 {
    layout.row_cy + SLOT_BASELINE * layout.size
}

/// Collapses every whitespace run (including newlines and tabs) into single spaces and trims.
fn normalize_single_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn is_cluster_extend(c: char) -> bool {
    c == '\u{200D}'
        || matches!(
            c as u32,
            0x0300..=0x036F
                | 0x1AB0..=0x1AFF
                | 0x1DC0..=0x1DFF
                | 0x20D0..=0x20FF
                | 0xFE00..=0xFE0F
                | 0xFE20..=0xFE2F
                | 0x1F3FB..=0x1F3FF
        )
}

fn is_regional_indicator(c: char) -> bool {
    (0x1F1E6..=0x1F1FF).contains(&(c as u32))
}

/// Byte offsets where a user-perceived character starts, so truncation never splits a combining
/// mark, variation selector, skin-tone modifier or ZWJ emoji sequence (lightweight grapheme walk).
fn cluster_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut prev: Option<char> = None;
    let mut ri_run = 0usize;
    for (i, ch) in text.char_indices() {
        let attach = match prev {
            None => false,
            Some(p) => {
                is_cluster_extend(ch)
                    || p == '\u{200D}'
                    || (is_regional_indicator(ch) && is_regional_indicator(p) && ri_run % 2 == 1)
            }
        };
        if !attach {
            starts.push(i);
        }
        if is_cluster_extend(ch) {
            ri_run = 0;
        } else if is_regional_indicator(ch) {
            ri_run = if attach { ri_run + 1 } else { 1 };
        } else {
            ri_run = 0;
        }
        prev = Some(ch);
    }
    starts
}

/// Keeps the start of `text` and appends "…" when it is wider than `limit` logical points at `px`.
fn truncate_head(text: &str, px: f32, font: Option<&Font>, limit: f32) -> String {
    let line = normalize_single_line(text);
    if line.is_empty() || measure_text(&line, px, font) <= limit {
        return line;
    }
    let ellipsis_w = measure_text("…", px, font);
    if limit < ellipsis_w {
        return String::new();
    }
    let starts = cluster_starts(&line);
    let mut fit = 0usize;
    for w in 1..=starts.len() {
        let end = starts.get(w).copied().unwrap_or(line.len());
        if measure_text(&line[..end], px, font) + ellipsis_w > limit {
            break;
        }
        fit = end;
    }
    let head = line[..fit].trim_end();
    let mut out = String::with_capacity(head.len() + '…'.len_utf8());
    out.push_str(head);
    out.push('…');
    out
}

/// Keeps the newest end of `text` with a leading "…" when it is wider than `limit` logical points
/// at `px` (spoken words: newest words stay visible on the right).
fn truncate_tail(text: &str, px: f32, font: Option<&Font>, limit: f32) -> String {
    let line = normalize_single_line(text);
    if line.is_empty() || measure_text(&line, px, font) <= limit {
        return line;
    }
    let ellipsis_w = measure_text("…", px, font);
    if limit < ellipsis_w {
        return String::new();
    }
    let starts = cluster_starts(&line);
    let mut start = line.len();
    for &s in starts.iter().rev() {
        if measure_text(&line[s..], px, font) + ellipsis_w > limit {
            break;
        }
        start = s;
    }
    let tail = line[start..].trim_start();
    let mut out = String::with_capacity(tail.len() + '…'.len_utf8());
    out.push('…');
    out.push_str(tail);
    out
}

/// Paints the single-line slot text (Geist Medium 12.5 pt * size, pure white) between the fox and
/// the waveform, head-truncated for replies and "Done", tail-truncated for spoken words.
fn paint_slot_text(
    pix: &mut Pixmap,
    layout: &NotchLayout,
    frame: &NotchFrame<'_>,
    px_scale: f32,
    face: Option<&Font>,
) {
    if frame.slot.kind == SlotKind::Empty {
        return;
    }
    let Some(font) = face else { return };
    let stop_visible = frame.visual.stop_active && frame.stop_alpha > 0.001;
    let (left, right) = text_slot_bounds(layout, stop_visible, face);
    let width = (right - left).max(0.0);
    if width <= 0.0 {
        return;
    }
    let px = slot_text_px(layout);
    let line = match frame.slot.kind {
        SlotKind::Speech => truncate_tail(frame.slot.text, px, Some(font), width),
        SlotKind::Reply | SlotKind::Done => truncate_head(frame.slot.text, px, Some(font), width),
        SlotKind::Empty => return,
    };
    if line.is_empty() {
        return;
    }
    let x_px = (left * px_scale).round() as i32;
    let y_px = (slot_baseline(layout) * px_scale).round() as i32;
    draw_text_alpha(pix, font, &line, px * px_scale, x_px, y_px, (255, 255, 255), 1.0);
}

fn paint_stop(
    pix: &mut Pixmap,
    layout: &NotchLayout,
    frame: &NotchFrame<'_>,
    px_scale: f32,
    medium: Option<&Font>,
    paint: &mut Paint,
) {
    let alpha = frame.stop_alpha.clamp(0.0, 1.0);
    if !frame.visual.stop_active || alpha <= 0.001 {
        return;
    }
    let Some(face) = medium else { return };
    let text_w = stop_text_width(medium);
    let left = layout.stop_right - text_w;
    let rgb = if frame.stop_hovered {
        let (px0, py0, pw, ph) = stop_pill_bounds(layout, medium);
        paint.set_color(Color::from_rgba8(255, 255, 255, (alpha * 255.0).round() as u8));
        if let Some(pill) = rounded_rect(px0, py0, pw, ph, 6.5) {
            pix.fill_path(&pill, paint, FillRule::Winding, Transform::from_scale(px_scale, px_scale), None);
        }
        (0, 0, 0)
    } else {
        (255, 255, 255)
    };
    let x_px = (left * px_scale).round() as i32;
    let y_px = ((layout.stop_cy + 4.4) * px_scale).round() as i32;
    draw_text_alpha(pix, face, STOP_TEXT, STOP_TEXT_PX * px_scale, x_px, y_px, rgb, alpha);
}

/// Paints one complete window frame (always the fixed maximum window size, transparent outside
/// the shape) in logical points scaled by `frame.px_scale`.
fn paint_notch(frame: &NotchFrame<'_>, regular: Option<&Font>, medium: Option<&Font>) -> Option<Pixmap> {
    let px_scale = frame.px_scale.max(0.5);
    let m = frame.metrics;
    let layout = notch_layout(m, frame.open, frame.size_pct);
    let w_px = (layout.window_w * px_scale).round().max(1.0) as u32;
    let h_px = (layout.window_h * px_scale).round().max(1.0) as u32;
    let mut pix = Pixmap::new(w_px, h_px)?;
    let mut paint = Paint::default();
    paint.anti_alias = true;
    // Physical notch rest shape (notched displays): opaque black, exactly the hardware notch size,
    // centred at the top edge. Reduce Motion cross-fades the expanded shape over this.
    if m.has_notch {
        let rw = layout.notch_w;
        let rh = layout.notch_h;
        let rx = (layout.window_w - rw) * 0.5;
        if let Some(rect) = tiny_skia::Rect::from_xywh(rx, 0.0, rw, rh) {
            paint.set_color(Color::BLACK);
            pix.fill_path(
                &PathBuilder::from_rect(rect),
                &paint,
                FillRule::Winding,
                Transform::from_scale(px_scale, px_scale),
                None,
            );
        }
    }

    let shape_alpha = frame.shape_alpha.clamp(0.0, 1.0);
    // Floating overlays start from a slim sliver; at rest (open == 0) nothing is painted.
    let draw_expanded = if m.has_notch {
        frame.open > 0.0005 || (shape_alpha > 0.0005 && shape_alpha < 0.999)
    } else {
        frame.open > 0.0005 && shape_alpha > 0.0005 && layout.w > 1.0 && layout.h > 1.0
    };
    let shape_local = if layout.w > 0.01 && layout.h > 0.01 {
        Some(notch_shape_path(layout.w, layout.h, layout.top_r, layout.bottom_r)?)
    } else {
        None
    };
    let shape_xform = Transform::from_row(
        px_scale,
        0.0,
        0.0,
        px_scale,
        layout.x * px_scale,
        layout.y * px_scale,
    );
    if draw_expanded && shape_alpha >= 0.999 {
        if let Some(shape) = &shape_local {
            paint.set_color(Color::BLACK);
            pix.fill_path(shape, &paint, FillRule::Winding, shape_xform, None);
        }
    }

    let content_alpha = frame.content_alpha.clamp(0.0, 1.0);
    if shape_alpha < 0.999 {
        // Reduce Motion: the whole overlay (shape + content at full strength) cross-fades as one
        // layer, so white content never outlives the black shape while opacity ramps.
        let mut layer = Pixmap::new(w_px, h_px)?;
        if draw_expanded {
            if let Some(shape) = &shape_local {
                paint.set_color(Color::BLACK);
                layer.fill_path(shape, &paint, FillRule::Winding, shape_xform, None);
            }
            if content_alpha > 0.001 {
                paint_fox_and_wave(&mut layer, &layout, frame, px_scale, &mut paint);
                paint_slot_text(&mut layer, &layout, frame, px_scale, medium.or(regular));
                paint_stop(&mut layer, &layout, frame, px_scale, medium.or(regular), &mut paint);
            }
        }
        if shape_alpha > 0.001 {
            pix.draw_pixmap(
                0,
                0,
                layer.as_ref(),
                &PixmapPaint {
                    opacity: shape_alpha,
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                },
                Transform::identity(),
                None,
            );
        }
        return Some(pix);
    }
    if content_alpha > 0.001 && draw_expanded {
        let direct = frame.open >= 0.999 && content_alpha >= 0.999;
        if direct {
            paint_fox_and_wave(&mut pix, &layout, frame, px_scale, &mut paint);
            paint_slot_text(&mut pix, &layout, frame, px_scale, medium.or(regular));
            paint_stop(&mut pix, &layout, frame, px_scale, medium.or(regular), &mut paint);
        } else {
            let mut layer = Pixmap::new(w_px, h_px)?;
            paint_fox_and_wave(&mut layer, &layout, frame, px_scale, &mut paint);
            paint_slot_text(&mut layer, &layout, frame, px_scale, medium.or(regular));
            paint_stop(&mut layer, &layout, frame, px_scale, medium.or(regular), &mut paint);
            let mask = shape_local
                .as_ref()
                .and_then(|shape| shape_mask(shape, w_px, h_px, shape_xform));
            pix.draw_pixmap(
                0,
                0,
                layer.as_ref(),
                &PixmapPaint {
                    opacity: content_alpha,
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                },
                Transform::identity(),
                mask.as_ref(),
            );
        }
    }
    Some(pix)
}

#[test]
fn voice_hotkey_is_hold_to_talk() {
    #[cfg(target_os = "macos")]
    {
        assert_eq!(hold_voice_step(rune::ShortcutPhase::Pressed), HoldVoiceStep::Start);
        assert_eq!(hold_voice_step(rune::ShortcutPhase::Released), HoldVoiceStep::Stop);
    }
}

#[test]
fn notch_shape_has_concave_top_and_convex_bottom() {
    let (w, h, tr, br) = (200.0_f32, 60.0_f32, 8.0_f32, 14.0_f32);
    let path = notch_shape_path(w, h, tr, br).unwrap();
    let bounds = path.bounds();
    assert!((bounds.left() - 0.0).abs() < 0.01 && (bounds.right() - w).abs() < 0.01);
    assert!((bounds.top() - 0.0).abs() < 0.01 && (bounds.bottom() - h).abs() < 0.01);
    let mut pix = Pixmap::new(w as u32, h as u32).unwrap();
    let mut paint = Paint::default();
    paint.set_color(Color::WHITE);
    pix.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    let opaque = |x: u32, y: u32| pix.pixel(x, y).is_some_and(|p| p.alpha() > 200);
    let clear = |x: u32, y: u32| pix.pixel(x, y).is_none_or(|p| p.alpha() < 40);
    // Concave top corners: the flare cuts the very corner out, while (tr, tr) is inside.
    assert!(clear(0, 0), "top-left corner sits outside the NotchShape flare");
    assert!(clear(w as u32 - 1, 0), "top-right corner sits outside the NotchShape flare");
    assert!(opaque(tr as u32 + 2, tr as u32));
    assert!(opaque((w - tr).round() as u32 - 2, tr as u32));
    // Convex bottom corners: the outer corner is cut, the middle of the bottom edge is solid.
    assert!(clear(0, h as u32 - 1));
    assert!(clear(w as u32 - 1, h as u32 - 1));
    assert!(opaque((w * 0.5) as u32, h as u32 - 1));
    assert!(opaque((w * 0.5) as u32, 0));
    // The analytic hit test agrees with the painted shape at those same sample points.
    assert!(!shape_contains_local(0.5, 0.5, w, h, tr, br));
    assert!(!shape_contains_local(w - 0.5, 0.5, w, h, tr, br));
    assert!(shape_contains_local(tr + 2.0, tr, w, h, tr, br));
    assert!(!shape_contains_local(1.0, h - 1.0, w, h, tr, br));
    assert!(shape_contains_local(w * 0.5, h - 0.5, w, h, tr, br));
}

#[test]
fn notch_metrics_follow_the_hardware_notch_and_floating_fallback() {
    // MacBook Air M4 13" (1470×956, aux areas 645.5 pt, safe top 32 pt, menubar 32 pt).
    let air = notch_metrics(ScreenMetrics::fallback());
    assert!(air.has_notch);
    assert_eq!(air.notch_w, 179.0);
    assert_eq!(air.notch_h, 32.0);
    assert_eq!(air.menubar_h, 32.0);

    // Another panel width changes the notch width from the auxiliary areas.
    let wide = notch_metrics(ScreenMetrics { frame_w: 1512.0, aux_left_w: 645.0, aux_right_w: 645.0, ..ScreenMetrics::fallback() });
    assert_eq!(wide.notch_w, 222.0);

    // Notchless Mac / Windows: floating design, physical notch absent.
    let floating = notch_metrics(ScreenMetrics::floating(24.0));
    assert!(!floating.has_notch);
    assert_eq!(floating.notch_w, 0.0);
    assert_eq!(floating.notch_h, 24.0);
}

#[test]
fn content_stays_inside_the_growing_shape_at_every_size() {
    let medium = geist(true);
    let notched = test_metrics();
    let floating = notch_metrics(ScreenMetrics::floating(24.0));
    for pct in [85u8, 100, 125] {
        let s = pct as f32 / 100.0;
        for m in [notched, floating] {
            for open in [0.0f32, 0.05, 0.12, 0.25, 0.42, 0.6, 0.78, 0.92, 1.0] {
                let l = notch_layout(m, open, pct);
                for (x, y) in [(l.fox_x, l.fox_y), (l.fox_x + l.fox_size, l.fox_y + l.fox_size)] {
                    assert!(shape_contains(&l, x, y), "{pct}% open {open}: fox outside the shape");
                    assert!(y >= 0.0 && y <= l.h, "{pct}% open {open}: fox outside the height");
                }
                let wave_top = l.wave_cy - WAVE_MAX_H * s * 0.5;
                let wave_bottom = l.wave_cy + WAVE_MAX_H * s * 0.5;
                for (x, y) in [
                    (l.wave_x, wave_top),
                    (l.wave_x + l.wave_w, wave_bottom),
                    (l.wave_x, wave_bottom),
                    (l.wave_x + l.wave_w, wave_top),
                ] {
                    assert!(shape_contains(&l, x, y), "{pct}% open {open}: waveform outside the shape");
                    assert!(y >= 0.0 && y <= l.h, "{pct}% open {open}: waveform outside the height");
                }
                let (px, py, pw, ph) = stop_pill_bounds(&l, medium);
                for (x, y) in [(px, py), (px + pw, py + ph), (px, py + ph), (px + pw, py)] {
                    assert!(shape_contains(&l, x, y), "{pct}% open {open}: Stop outside the shape");
                    assert!(y >= 0.0 && y <= l.h, "{pct}% open {open}: Stop outside the height");
                }
                let (tl, tr) = text_slot_bounds(&l, false, medium);
                assert!(tl > l.fox_x + l.fox_size, "{pct}% open {open}: slot overlaps fox");
                assert!(tr < l.wave_x, "{pct}% open {open}: slot overlaps waveform");
                assert!(tl >= l.x + l.top_r && tr <= l.x + l.w - l.top_r, "{pct}% open {open}: slot outside body");
                for x in [tl, (tl + tr) * 0.5, tr] {
                    assert!(shape_contains(&l, x, l.row_cy), "{pct}% open {open}: slot outside shape");
                }
                let (tl_stop, tr_stop) = text_slot_bounds(&l, true, medium);
                assert_eq!(tl_stop, tl);
                assert!(tr_stop <= tr && tr_stop >= tl_stop);
                if tr_stop > tl_stop + 0.01 {
                    assert!(tr_stop <= px - SLOT_GAP * s + 0.001, "{pct}% open {open}: slot overlaps Stop pill");
                }
                // At full open the row sits below the notch and keeps its 16 pt side padding.
                if open == 1.0 && m.has_notch {
                    assert_eq!((l.row_y, l.row_cy), (l.notch_h, l.notch_h + l.row_h * 0.5));
                }
            }
        }
    }
}

#[test]
fn layout_matches_the_minimal_design_at_100_percent() {
    let m = notch_metrics(ScreenMetrics::fallback());
    let (win_w, win_h) = window_size_pt(m);
    // Fixed maximum window: 125% targets plus 1 pt headroom, never resized per frame.
    assert_eq!((win_w, win_h), (332.0, 68.0));

    // Rest: the exact physical notch, centred, square corners at open = 0.
    let rest = notch_layout(m, 0.0, 100);
    assert_eq!((rest.w, rest.h), (179.0, 32.0));
    assert_eq!((rest.x, rest.y), ((332.0 - 179.0) * 0.5, 0.0));
    assert_eq!((rest.top_r, rest.bottom_r), (0.0, 0.0));

    // Open at 100%: 300 pt wide, 28 pt taller than the notch, 16 pt side padding, 8/14 radii.
    let open = notch_layout(m, 1.0, 100);
    assert_eq!((open.target_w, open.target_h), (300.0, 60.0));
    assert_eq!((open.w, open.h), (300.0, 60.0));
    assert_eq!((open.top_r, open.bottom_r), (8.0, 14.0));
    assert_eq!((open.x, open.y), (16.0, 0.0));
    assert_eq!((open.row_y, open.row_h, open.row_cy), (32.0, 28.0, 46.0));
    // fox left at 16 pt inside the straight body edge (which the 8 pt concave flare insets), 16 pt
    // square, centred in the row.
    assert_eq!((open.fox_x, open.fox_y, open.fox_size), (40.0, 38.0, 16.0));
    assert_eq!(open.fox_x, open.x + TOP_R + PAD_X);
    // Five thin bars right-aligned 16 pt inside the right body edge.
    assert_eq!((open.bar_w, open.bar_gap, open.wave_w), (2.0, 3.0, 22.0));
    assert_eq!(open.wave_x, open.x + 300.0 - TOP_R - PAD_X - 22.0);
    assert!((open.wave_x + open.wave_w - (open.x + open.w - TOP_R - PAD_X)).abs() < 0.01);
    assert_eq!(open.wave_cy, 46.0);
    assert_eq!(open.stop_right, open.wave_x - STOP_GAP);
    // Single-line text slot: 8 pt right of the fox (64 pt) to 8 pt left of the waveform (262 pt),
    // clamped one more gap left of the Stop pill while Stop is visible.
    assert_eq!((open.text_left, open.text_right), (64.0, 262.0));
    let medium = geist(true);
    assert_eq!(text_slot_bounds(&open, false, medium), (64.0, 262.0));
    let (pill_x, _, _, _) = stop_pill_bounds(&open, medium);
    let (slot_l, slot_r) = text_slot_bounds(&open, true, medium);
    assert_eq!(slot_l, 64.0);
    assert!((slot_r - (pill_x - SLOT_GAP)).abs() < 0.01);
    assert!((slot_text_px(&open) - SLOT_TEXT_PX).abs() < 0.001);
    assert!((slot_baseline(&open) - (46.0 + SLOT_BASELINE)).abs() < 0.001);
    // Window stays fixed across the whole spring, only the shape inside changes.
    let mid = notch_layout(m, 0.5, 100);
    assert_eq!((mid.window_w, mid.window_h), (win_w, win_h));
    assert!((mid.w - (179.0 + 121.0 * 0.5)).abs() < 0.01);
    assert!((mid.h - (32.0 + 28.0 * 0.5)).abs() < 0.01);
    assert!((mid.x - (win_w - mid.w) * 0.5).abs() < 0.01);
    assert!((mid.top_r - 4.0).abs() < 0.01 && (mid.bottom_r - 7.0).abs() < 0.01);
}

#[test]
fn size_slider_scales_everything_except_the_physical_notch() {
    let m = notch_metrics(ScreenMetrics::fallback());
    let win = window_size_pt(m);
    let medium = geist(true);
    let mut sizes = Vec::new();
    for pct in [85u8, 100, 125] {
        let s = pct as f32 / 100.0;
        let l = notch_layout(m, 1.0, pct);
        sizes.push((pct, l));
        // Physical notch dimensions stay fixed.
        assert_eq!((l.notch_w, l.notch_h), (179.0, 32.0));
        assert_eq!((l.window_w, l.window_h), win, "window never resizes with the slider");
        assert_eq!(l.size_pct, pct);
        // Width (the extra beside the notch), extra height, fox, bars and spacing scale together.
        assert!((l.target_w - (179.0 + 121.0 * s)).abs() < 0.01, "{pct}% width");
        assert!((l.target_h - (32.0 + 28.0 * s)).abs() < 0.01, "{pct}% height");
        assert!((l.row_h - 28.0 * s).abs() < 0.01);
        assert!((l.fox_size - 16.0 * s).abs() < 0.01);
        assert!((l.fox_x - (l.x + TOP_R * s + 16.0 * s)).abs() < 0.01);
        assert!((l.bar_w - 2.0 * s).abs() < 0.01);
        assert!((l.bar_gap - 3.0 * s).abs() < 0.01);
        assert!((l.wave_w - 22.0 * s).abs() < 0.01);
        assert!((l.wave_x + l.wave_w - (l.x + l.w - TOP_R * s - 16.0 * s)).abs() < 0.01);
        assert!((l.stop_right - (l.wave_x - 12.0 * s)).abs() < 0.01);
        // Nothing clips at rest: fox, bars (tallest 14 pt * s) and Stop all sit inside the row
        // and the 16 pt * s side padding.
        assert!(l.fox_x >= l.x + TOP_R * s + 16.0 * s - 0.01);
        assert!(l.fox_y >= l.row_y - 0.01 && l.fox_y + l.fox_size <= l.row_y + l.row_h + 0.01);
        assert!(l.wave_x + l.wave_w <= l.x + l.w - TOP_R * s - 16.0 * s + 0.01);
        assert!(l.wave_cy - WAVE_MAX_H * s * 0.5 >= l.row_y - 0.01);
        assert!(l.wave_cy + WAVE_MAX_H * s * 0.5 <= l.row_y + l.row_h + 0.01);
        let (sx0, sy0, sx1, sy1) = stop_hit_box(&l, medium);
        let stop_left = l.stop_right - stop_text_width(medium);
        assert!(stop_left > l.fox_x + l.fox_size + 20.0, "{pct}% has room for Stop");
        assert!(sx0 >= l.x && sx1 <= l.wave_x, "{pct}% Stop hit box stays between fox and wave");
        assert!(sy0 >= l.row_y - 1.0 && sy1 <= l.row_y + l.row_h + 1.0);
        // Text slot scales with the size slider between the fox and the waveform, and clears Stop.
        assert!((l.text_left - (l.fox_x + l.fox_size + SLOT_GAP * s)).abs() < 0.01, "{pct}% slot left");
        assert!((l.text_right - (l.wave_x - SLOT_GAP * s)).abs() < 0.01, "{pct}% slot right");
        assert!(l.text_left > l.fox_x + l.fox_size && l.text_right < l.wave_x);
        let (_, slot_r_stop) = text_slot_bounds(&l, true, medium);
        let (pill_x, _, _, _) = stop_pill_bounds(&l, medium);
        assert!(slot_r_stop <= pill_x - SLOT_GAP * s + 0.001, "{pct}% slot clears Stop pill");
        assert!(slot_r_stop > l.text_left + 60.0, "{pct}% still fits text beside Stop");
        assert!((slot_text_px(&l) - 12.5 * s).abs() < 0.001);
        assert!((slot_baseline(&l) - (l.row_cy + SLOT_BASELINE * s)).abs() < 0.001);
        assert!(slot_baseline(&l) > l.row_y && slot_baseline(&l) < l.row_y + l.row_h);
        // Row content stays inside the shape.
        assert!(l.row_y + l.row_h <= l.h + 0.001);
        assert!(l.fox_y >= l.y && l.fox_y + l.fox_size <= l.y + l.h);
    }
    // Bigger sizes produce strictly bigger shapes.
    assert!(sizes[0].1.w < sizes[1].1.w && sizes[1].1.w < sizes[2].1.w);
    assert!(sizes[0].1.h < sizes[1].1.h && sizes[1].1.h < sizes[2].1.h);
    // Out-of-range / off-step percentages normalize exactly like the config helper.
    assert_eq!(notch_layout(m, 1.0, 10).size_pct, 85);
    assert_eq!(notch_layout(m, 1.0, 113).size_pct, 115);
    assert_eq!(notch_layout(m, 1.0, 250).size_pct, 125);
}

fn simulate_motion(active_steps: &[(f32, bool)]) -> (NotchMotion, Vec<(f32, f32, f32)>) {
    let mut motion = NotchMotion::default();
    let mut trace = Vec::new();
    let dt = 1.0 / 240.0;
    for &(secs, active) in active_steps {
        let steps = (secs / dt).round() as usize;
        for _ in 0..steps {
            motion.step(active, false, dt);
            trace.push((motion.expand.x, motion.content, motion.fade));
        }
    }
    (motion, trace)
}

#[test]
fn spring_opens_gently_over_about_a_third_of_a_second() {
    let mut motion = NotchMotion::default();
    let dt = 1.0 / 120.0;
    let mut peak = 0.0f32;
    let mut content_full_at = None;
    let mut settled_at = None;
    for i in 0..240 {
        motion.step(true, false, dt);
        peak = peak.max(motion.expand.x);
        if content_full_at.is_none() && motion.content >= 1.0 {
            content_full_at = Some((i + 1) as f32 * dt);
        }
        if settled_at.is_none() && motion.settled(true) {
            settled_at = Some((i + 1) as f32 * dt);
        }
    }
    // Almost no bounce: ≤1% overshoot (design ≈0.15%), still a spring rather than a clamp.
    assert!(peak > 1.0 && peak < 1.01, "opening overshoot {peak}");
    // Content fades in over 100 ms after expansion starts.
    let fade = content_full_at.expect("content fades in");
    assert!((fade - CONTENT_FADE_IN_SECS).abs() <= dt + 1e-4, "content fade took {fade}s");
    // About 0.35 s response.
    let settle = settled_at.expect("opening settles");
    assert!(settle > 0.25 && settle < 0.45, "opening settled in {settle}s");
    assert!((motion.shape_open() - 1.0).abs() < 0.001);
    assert_eq!(motion.content_alpha(), 1.0);
}

#[test]
fn close_fades_content_first_then_collapses_faster_with_no_overshoot() {
    let (mut motion, _) = simulate_motion(&[(1.5, true)]);
    assert!(motion.settled(true));
    let dt = 1.0 / 120.0;
    let mut settle_at = None;
    let mut min_x = 1.0f32;
    let mut max_x_while_open = 1.0f32;
    let mut content_zero_at = None;
    let mut shape_at_content_zero = None;
    for i in 0..240 {
        motion.step(false, false, dt);
        let t = (i + 1) as f32 * dt;
        min_x = min_x.min(motion.expand.x);
        if motion.content > 0.0 {
            // As long as content is still visible the shape holds its position (no collapse yet,
            // no upward bounce).
            max_x_while_open = max_x_while_open.max(motion.expand.x);
            assert!(motion.expand.x > 0.999, "shape started collapsing before content faded: {} at {t}", motion.expand.x);
        }
        if content_zero_at.is_none() && motion.content <= 0.0 {
            content_zero_at = Some(t);
            shape_at_content_zero = Some(motion.expand.x);
        }
        if settle_at.is_none() && motion.settled(false) {
            settle_at = Some(t);
        }
    }
    let content_zero = content_zero_at.expect("content fades out");
    assert!((content_zero - CLOSE_CONTENT_FADE_SECS).abs() <= dt + 1e-4, "fade-out took {content_zero}s");
    assert!(shape_at_content_zero.unwrap() > 0.95, "shape holds until content has faded");
    assert!(max_x_while_open <= 1.0001, "no upward bounce while closing: {max_x_while_open}");
    assert!(min_x >= -1e-5, "critically damped close must not overshoot below the notch: {min_x}");
    let close_settle = settle_at.expect("close settles");
    // Close is faster than open (open ≈0.36 s): 70 ms content fade + critically damped collapse.
    assert!(close_settle < 0.35, "close took {close_settle}s");
    assert!(close_settle < 0.36);
    assert_eq!(motion.shape_open(), 0.0);
    assert!(motion.hidden());
}

#[test]
fn rapid_toggling_continues_from_the_current_position_with_no_jumps() {
    // Open 0.12 s, close 0.05 s (mid content fade), reopen 0.04 s, close 0.03 s, reopen to settle.
    let mut motion = NotchMotion::default();
    let dt = 1.0 / 120.0;
    let mut prev;
    let mut switches = 0;
    let seq = [(0.12, true), (0.05, false), (0.04, true), (0.03, false), (1.2, true)];
    for (secs, active) in seq {
        // Flip the target: the very next small step must continue from the current values.
        let before = (motion.expand.x, motion.content);
        motion.step(active, false, dt * 0.25);
        let after = (motion.expand.x, motion.content);
        assert!((after.0 - before.0).abs() < 0.03, "shape jumped on toggle {before:?} -> {after:?}");
        assert!((after.1 - before.1).abs() < 0.03, "content jumped on toggle {before:?} -> {after:?}");
        prev = (motion.expand.x, motion.content, motion.shape_open());
        switches += 1;
        let steps = (secs / dt).round() as usize;
        for _ in 0..steps {
            motion.step(active, false, dt);
            let now = (motion.expand.x, motion.content, motion.shape_open());
            assert!((now.0 - prev.0).abs() < 0.12, "shape step jump {} -> {}", prev.0, now.0);
            assert!((now.1 - prev.1).abs() < 0.16, "content step jump {} -> {}", prev.1, now.1);
            assert!(now.0 >= -0.02 && now.0 <= 1.02, "shape stayed in range: {}", now.0);
            assert!((0.0..=1.0).contains(&now.1));
            assert!(now.2 >= 0.0 && now.2 <= 1.01, "shape progress stayed in range: {}", now.2);
            prev = now;
        }
    }
    assert_eq!(switches, 5);
    assert!(motion.settled(true));
    assert!((motion.expand.x - 1.0).abs() < 0.001);
    assert_eq!(motion.content, 1.0);

    // Reversing while the shape is mid-collapse (content already 0) also starts from where it is.
    let (mut mid, _) = simulate_motion(&[(1.5, true)]);
    for _ in 0..20 {
        mid.step(false, false, dt);
    }
    let x_mid = mid.expand.x;
    assert!(x_mid > 0.0 && x_mid < 1.0, "shape is mid-collapse: {x_mid}");
    mid.step(true, false, dt * 0.25);
    assert!((mid.expand.x - x_mid).abs() < 0.02, "reopen continues from current collapse position");
    assert!(mid.content > 0.0 && mid.content < 0.1);

    // Toggling off while still opening fades content first, then collapses without overshoot.
    let (mut early, _) = simulate_motion(&[(0.10, true)]);
    assert!(early.expand.x > 0.3 && early.expand.x < 0.8);
    let mut min_x = early.expand.x;
    for _ in 0..60 {
        early.step(false, false, dt);
        min_x = min_x.min(early.expand.x);
    }
    assert!(early.settled(false));
    assert!(min_x >= -1e-5, "no undershoot after reversing mid-open: {min_x}");
}

#[test]
fn reduce_motion_uses_a_short_fade_without_scaling() {
    let mut motion = NotchMotion::default();
    let dt = 1.0 / 120.0;
    let mut half_at = None;
    let mut full_at = None;
    for i in 0..120 {
        motion.step(true, true, dt);
        // Geometry is the fully open shape from the start: no scaling animation at all.
        assert_eq!(motion.shape_open(), 1.0);
        let t = (i + 1) as f32 * dt;
        if half_at.is_none() && motion.fade >= 0.5 {
            half_at = Some(t);
        }
        if full_at.is_none() && motion.settled(true) {
            full_at = Some(t);
        }
        assert!((motion.shape_alpha() - motion.fade).abs() < 1e-6);
        assert!((motion.content_alpha() - motion.fade).abs() < 1e-6);
    }
    let half = half_at.expect("fade midpoint");
    let full = full_at.expect("fade in");
    assert!((half - REDUCE_FADE_IN_SECS * 0.5).abs() <= dt + 1e-3, "fade midpoint {half}");
    assert!((full - REDUCE_FADE_IN_SECS).abs() <= dt + 1e-4, "fade-in {full}");
    let mut out_at = None;
    for i in 0..60 {
        motion.step(false, true, dt);
        if out_at.is_none() && motion.settled(false) {
            out_at = Some((i + 1) as f32 * dt);
        }
    }
    let out = out_at.expect("fade out");
    assert!((out - REDUCE_FADE_OUT_SECS).abs() <= dt + 1e-4, "fade-out {out}");
    assert!(out < full, "Reduce Motion close fade ({out}s) is shorter than its open fade ({full}s)");
    assert_eq!(motion.shape_open(), 0.0);
    assert!(motion.hidden());

    // Re-toggling mid-fade continues from the current opacity.
    let mut m2 = NotchMotion::default();
    for _ in 0..8 {
        m2.step(true, true, dt);
    }
    let mid = m2.fade;
    assert!(mid > 0.3 && mid < 0.7);
    m2.step(false, true, dt);
    assert!(m2.fade < mid && m2.fade > mid - 0.15, "fade reverses continuously");
    m2.step(true, true, dt);
    assert!(m2.fade > mid - 0.15 && m2.fade <= 1.0 - 1e-6 + 0.02);
    assert_eq!(m2.shape_open(), 1.0);

    // Switching Reduce Motion on mid-spring picks up the current progress as opacity.
    let (mut mid_open, _) = simulate_motion(&[(0.1, true)]);
    let x = mid_open.expand.x;
    mid_open.step(true, true, dt * 0.25);
    assert!(mid_open.fade >= x - 0.02, "entering Reduce Motion keeps visible progress");
}

#[test]
fn five_bars_react_to_mic_level_and_thinking_pulses_softly() {
    assert_eq!(wave_bar_levels(&[0.0; 16]), [0.0; 5]);
    let mut levels = [0.0f32; 16];
    levels[7] = 0.9; // bin inside bar 2's band (6..9)
    let mapped = wave_bar_levels(&levels);
    assert_eq!(mapped, [0.0, 0.0, 0.9, 0.0, 0.0]);
    assert_eq!(wave_bar_levels(&[1.0; 16]), [1.0; 5]);

    // Live bars get taller with louder microphone input and stay thin, never zero-height.
    let quiet = [0.0f32; 16];
    let loud = [0.9f32; 16];
    for i in 0..WAVE_BARS {
        let h_quiet = wave_bar_height(WaveMode::Live, i, &quiet, 0.3);
        let h_loud = wave_bar_height(WaveMode::Live, i, &loud, 0.3);
        assert!(h_loud > h_quiet + 5.0, "bar {i} reacts to mic level: {h_quiet} -> {h_loud}");
        assert!(h_quiet >= WAVE_MIN_H - 1e-4);
        assert!(h_loud <= WAVE_MAX_H + 1e-3);
    }
    // Ambient breathing keeps silent listening alive within the thin range.
    let h_a = wave_bar_height(WaveMode::Live, 2, &quiet, 0.0);
    let h_b = wave_bar_height(WaveMode::Live, 2, &quiet, 0.6);
    assert!((h_a - h_b).abs() > 0.05 && (h_a - h_b).abs() < 0.5);

    // Thinking: the same five bars pulse with a subtle staggered cycle, never taller than 10 pt.
    let mut seen = std::collections::BTreeSet::new();
    for step in 0..40 {
        let sec = step as f32 * 0.05;
        for i in 0..WAVE_BARS {
            let h = wave_bar_height(WaveMode::Pulse, i, &loud, sec);
            assert!((WAVE_PULSE_MIN_H - 1e-4..=WAVE_PULSE_MAX_H + 1e-3).contains(&h), "pulse height {h}");
            assert!(h < WAVE_MAX_H, "thinking pulse stays subtler than live speech");
            seen.insert((h * 20.0) as i32);
        }
    }
    assert!(seen.len() > 15, "pulse animates smoothly");
    // Bars are out of phase (a travelling pulse, not one flat block).
    let t = 0.25;
    let heights: Vec<f32> = (0..WAVE_BARS).map(|i| wave_bar_height(WaveMode::Pulse, i, &loud, t)).collect();
    let spread = heights.iter().copied().fold(f32::MIN, f32::max) - heights.iter().copied().fold(f32::MAX, f32::min);
    assert!(spread > 2.0, "pulse staggers across bars: {heights:?}");

    // Resting (done hold): gentle breathing within 3–6.5 pt.
    for step in 0..80 {
        let sec = step as f32 * 0.13;
        for i in 0..WAVE_BARS {
            let h = wave_bar_height(WaveMode::Rest, i, &quiet, sec);
            assert!((WAVE_REST_MIN_H - 1e-4..=WAVE_REST_MAX_H + 1e-3).contains(&h), "rest height {h}");
        }
    }
    assert_ne!(
        wave_bar_height(WaveMode::Rest, 1, &quiet, 0.0),
        wave_bar_height(WaveMode::Rest, 1, &quiet, 0.8)
    );
}

#[cfg(test)]
fn test_metrics() -> NotchMetrics {
    notch_metrics(ScreenMetrics::fallback())
}

#[cfg(test)]
fn test_frame(open: f32, size_pct: u8, visual: NotchVisual, wave: [f32; 16]) -> NotchFrame<'static> {
    NotchFrame {
        open,
        shape_alpha: 1.0,
        content_alpha: if open >= 0.999 { 1.0 } else { 0.0 },
        stop_alpha: 0.0,
        stop_hovered: false,
        visual,
        wave,
        size_pct,
        px_scale: 2.0,
        metrics: test_metrics(),
        slot: SlotContent::EMPTY,
    }
}

fn live_visual(seconds: f32) -> NotchVisual {
    NotchVisual { mode: WaveMode::Live, seconds, stop_active: true }
}

fn sample_wave() -> [f32; 16] {
    [0.12, 0.3, 0.55, 0.2, 0.85, 0.5, 0.25, 0.15, 0.7, 0.95, 0.55, 0.3, 0.18, 0.4, 0.22, 0.1]
}

#[cfg(test)]
fn paint_test(frame: &NotchFrame<'_>) -> Pixmap {
    paint_notch(frame, geist(false), geist(true)).expect("paint frame")
}

#[cfg(test)]
fn frame_for(m: NotchMetrics, open: f32, size_pct: u8, visual: NotchVisual, wave: [f32; 16]) -> NotchFrame<'static> {
    let mut f = test_frame(open, size_pct, visual, wave);
    f.metrics = m;
    f
}

#[cfg(test)]
fn pulse_visual() -> NotchVisual {
    NotchVisual { mode: WaveMode::Pulse, seconds: 0.35, stop_active: true }
}

#[cfg(test)]
fn rest_visual() -> NotchVisual {
    NotchVisual { mode: WaveMode::Rest, seconds: 0.6, stop_active: false }
}

/// Bounding box (logical points) and pixel count of where two painted frames differ.
#[cfg(test)]
fn diff_bounds(a: &Pixmap, b: &Pixmap, scale: f32) -> (Option<(f32, f32, f32, f32)>, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut count = 0u32;
    for y in 0..a.height() {
        for x in 0..a.width() {
            let key = |p: Option<tiny_skia::PremultipliedColorU8>| p.map(|p| (p.red(), p.green(), p.blue(), p.alpha()));
            if key(a.pixel(x, y)) != key(b.pixel(x, y)) {
                let px = x as f32 / scale;
                let py = y as f32 / scale;
                x0 = x0.min(px);
                y0 = y0.min(py);
                x1 = x1.max(px);
                y1 = y1.max(py);
                count += 1;
            }
        }
    }
    if count == 0 { (None, 0) } else { (Some((x0, y0, x1, y1)), count) }
}

#[cfg(test)]
#[derive(Default, Debug)]
struct Bounds {
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    count: u32,
}

#[cfg(test)]
impl Bounds {
    fn from_filter(pix: &Pixmap, f: impl Fn(&tiny_skia::PremultipliedColorU8) -> bool) -> Self {
        let mut b = Bounds { min_x: u32::MAX, min_y: u32::MAX, ..Default::default() };
        for y in 0..pix.height() {
            for x in 0..pix.width() {
                if let Some(px) = pix.pixel(x, y) {
                    if f(&px) {
                        b.min_x = b.min_x.min(x);
                        b.min_y = b.min_y.min(y);
                        b.max_x = b.max_x.max(x);
                        b.max_y = b.max_y.max(y);
                        b.count += 1;
                    }
                }
            }
        }
        b
    }

    fn inside(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> bool {
        self.count > 0
            && self.min_x as f32 >= x0 - 1.0
            && self.min_y as f32 >= y0 - 1.0
            && self.max_x as f32 <= x1 + 1.0
            && self.max_y as f32 <= y1 + 1.0
    }
}

#[test]
fn paint_listening_frame_is_minimal_monochrome_and_never_clips() {
    let frame = test_frame(1.0, 100, live_visual(0.35), sample_wave());
    let pix = paint_test(&frame);
    let (win_w, win_h) = window_size_pt(test_metrics());
    assert_eq!((pix.width(), pix.height()), ((win_w * 2.0) as u32, (win_h * 2.0) as u32));
    let layout = notch_layout(test_metrics(), 1.0, 100);
    let scale = 2.0;

    // Every pixel is monochrome (pure black, white or their anti-aliased grey/fade).
    for px in pix.pixels() {
        assert_eq!((px.red(), px.green(), px.blue()), (px.red(), px.red(), px.red()), "monochrome only");
    }
    // Transparent outside the shape: window corners and the concave top flares are clear.
    let alpha_at = |x: f32, y: f32| {
        pix.pixel((x * scale) as u32, (y * scale) as u32).map_or(0, |p| p.alpha())
    };
    assert_eq!(alpha_at(0.5, 0.5), 0, "window corner is click-through");
    assert_eq!(alpha_at(win_w - 0.5, 0.5), 0);
    assert_eq!(alpha_at(win_w * 0.5, win_h - 0.5), 0, "below the shape is transparent");
    assert_eq!(alpha_at(layout.x + 0.5, 0.5), 0, "top-left concave flare is clear");
    assert_eq!(alpha_at(layout.x + layout.w - 0.5, 0.5), 0, "top-right concave flare is clear");
    // The opaque body is pure black, 60 pt tall, and its straight sides sit inside the concave
    // 8 pt top flares (so the 300 pt silhouette tapers from 300 pt at the screen edge to a
    // 284 pt body). Measure the body through the row; all opaque pixels stay inside the shape.
    let opaque = Bounds::from_filter(&pix, |p| p.alpha() > 250);
    assert!(opaque.inside(layout.x * scale - 1.0, 0.0, (layout.x + layout.w) * scale + 1.0, layout.h * scale));
    assert!(((opaque.max_y - opaque.min_y + 1) as f32 - layout.h * scale).abs() <= 2.5);
    let row = (layout.row_y * scale) as u32;
    let mut body_left = None;
    let mut body_right = None;
    for x in 0..pix.width() {
        if pix.pixel(x, row).is_some_and(|p| p.alpha() > 250) {
            body_left.get_or_insert(x);
            body_right = Some(x);
        }
    }
    let body_left = body_left.unwrap() as f32;
    let body_right = body_right.unwrap() as f32;
    assert!(((layout.x + layout.top_r) * scale - body_left).abs() <= 2.5, "left body edge {body_left}");
    assert!(((layout.x + layout.w - layout.top_r) * scale - 1.0 - body_right).abs() <= 2.5, "right body edge {body_right}");
    for y in (layout.h * 0.4 * scale) as u32..(layout.h * 0.6 * scale) as u32 {
        for x in ((layout.x + layout.top_r) * scale + 2.0) as u32..((layout.x + layout.w - layout.top_r) * scale - 2.0) as u32 {
            let px = pix.pixel(x, y).unwrap();
            assert_eq!(px.alpha(), 255, "body opaque at {x},{y}");
        }
    }

    // White content: fox on the left, five bars on the right, nothing in between (no pill, no
    // spinner, no "Listening" label, no Stop while not hovered).
    let white = Bounds::from_filter(&pix, |p| p.alpha() > 200 && p.red() > 180);
    assert!(white.count > 100, "content is painted");
    assert!(white.min_x as f32 >= (layout.fox_x * scale) - 1.0, "fox starts at the 16 pt padding");
    assert!(white.min_y as f32 >= layout.row_y * scale - 1.0);
    assert!(white.max_y as f32 <= (layout.row_y + layout.row_h) * scale + 1.0);
    assert!(white.max_x as f32 <= ((layout.wave_x + layout.wave_w) * scale) + 1.0);
    // fox pixels exist in the fox square.
    let fox_pixels = Bounds::from_filter(&pix, |p| p.alpha() > 200 && p.red() > 150);
    assert!(fox_pixels.count > 60);
    let count_region = |x0: f32, y0: f32, x1: f32, y1: f32| -> u32 {
        let mut n = 0;
        for y in (y0 * scale).floor() as u32..(y1 * scale).ceil() as u32 {
            for x in (x0 * scale).floor() as u32..(x1 * scale).ceil() as u32 {
                if let Some(p) = pix.pixel(x.min(pix.width() - 1), y.min(pix.height() - 1)) {
                    if p.alpha() > 60 && p.red() > 40 {
                        n += 1;
                    }
                }
            }
        }
        n
    };
    assert!(count_region(layout.fox_x - 1.0, layout.fox_y - 1.0, layout.fox_x + layout.fox_size + 1.0, layout.fox_y + layout.fox_size + 1.0) > 80, "fox visible");
    assert!(count_region(layout.wave_x - 1.0, layout.row_y, layout.wave_x + layout.wave_w + 1.0, layout.row_y + layout.row_h) > 100, "5-bar wave visible");
    // Between the fox and the waveform there is nothing when Stop is not hovered.
    assert_eq!(
        count_region(layout.fox_x + layout.fox_size + 6.0, layout.row_y, layout.wave_x - 4.0, layout.row_y + layout.row_h),
        0,
        "no Listening pill, spinner or placeholder text in the middle of the row"
    );
    // Exactly five distinct bars: five clusters of white columns at the wave position.
    let mut bars = 0;
    let mut in_bar = false;
    let x0 = ((layout.wave_x - 1.0) * scale).max(0.0) as u32;
    let x1 = ((layout.wave_x + layout.wave_w + 1.0) * scale).ceil() as u32;
    for x in x0..x1 {
        let mut lit = false;
        for y in (layout.row_y * scale) as u32..((layout.row_y + layout.row_h) * scale) as u32 {
            if let Some(p) = pix.pixel(x, y) {
                if p.red() > 120 && p.alpha() > 200 {
                    lit = true;
                    break;
                }
            }
        }
        if lit && !in_bar {
            bars += 1;
        }
        in_bar = lit;
    }
    assert_eq!(bars, 5, "thin 5-bar waveform");
}

#[cfg(test)]
fn max_bar_height(pix: &Pixmap, layout: &NotchLayout, scale: f32) -> f32 {
    let mut best = 0.0f32;
    for i in 0..WAVE_BARS {
        let bx = layout.wave_x + i as f32 * (layout.bar_w + layout.bar_gap) + layout.bar_w * 0.5;
        let x = (bx * scale).round() as u32;
        let mut count = 0;
        for y in 0..pix.height() {
            if let Some(p) = pix.pixel(x.min(pix.width() - 1), y) {
                if p.red() > 120 && p.alpha() > 200 {
                    count += 1;
                }
            }
        }
        best = best.max(count as f32 / scale);
    }
    best
}

#[test]
fn waveform_reacts_to_levels_and_fits_each_size_without_clipping() {
    let loud = [0.95f32; 16];
    let quiet = [0.0f32; 16];
    for pct in [85u8, 100, 125] {
        let layout = notch_layout(test_metrics(), 1.0, pct);
        let quiet_pix = paint_test(&test_frame(1.0, pct, live_visual(0.3), quiet));
        let loud_pix = paint_test(&test_frame(1.0, pct, live_visual(0.3), loud));
        assert_ne!(quiet_pix.data(), loud_pix.data(), "{pct}%: waveform reacts to mic level");
        let h_quiet = max_bar_height(&quiet_pix, &layout, 2.0);
        let h_loud = max_bar_height(&loud_pix, &layout, 2.0);
        assert!(h_loud > h_quiet + 5.0 * layout.size, "{pct}%: loud {h_loud} vs quiet {h_quiet}");
        assert!(h_loud <= WAVE_MAX_H * layout.size + 1.0, "{pct}%: bars stay thin");
        // The only difference between silent and loud frames sits inside the waveform slot.
        let scale = 2.0;
        for (i, (a, b)) in quiet_pix.data().chunks_exact(4).zip(loud_pix.data().chunks_exact(4)).enumerate() {
            if a != b {
                let px = (i % quiet_pix.width() as usize) as f32;
                let py = (i / quiet_pix.width() as usize) as f32;
                assert!(px >= (layout.wave_x - 1.0) * scale && px <= (layout.wave_x + layout.wave_w + 1.0) * scale, "{pct}%: diff outside wave x at {px}");
                assert!(py >= layout.row_y * scale - 1.0 && py <= (layout.row_y + layout.row_h) * scale + 1.0, "{pct}%: diff outside row y at {py}");
            }
        }
        // White content pixels never cross the 16 pt * size side padding.
        let content = Bounds::from_filter(&loud_pix, |p| p.alpha() > 200 && p.red() > 180);
        let shape_x0 = layout.x * scale;
        let shape_x1 = (layout.x + layout.w) * scale;
        assert!(content.min_x as f32 >= shape_x0 + layout.pad_x * scale - 1.5, "{pct}% left padding");
        assert!(content.max_x as f32 <= shape_x1 - layout.pad_x * scale + 1.5, "{pct}% right padding");
        assert!(content.min_y as f32 >= layout.row_y * scale - 1.0, "{pct}% top row edge");
        assert!(content.max_y as f32 <= (layout.row_y + layout.row_h) * scale + 1.0, "{pct}% bottom row edge");
    }
}

#[test]
fn paint_hover_stop_only_appears_on_hover_and_when_stoppable() {
    let base = test_frame(1.0, 100, live_visual(0.35), sample_wave());
    let layout = notch_layout(test_metrics(), 1.0, 100);
    let scale = 2.0;
    let without = paint_test(&base);

    let mut hover = base;
    hover.stop_alpha = 1.0;
    let hover_pix = paint_test(&hover);
    assert_ne!(without.data(), hover_pix.data(), "hovering reveals Stop");
    // Hover diff stays within the Stop hit box.
    let (bx0, by0, bx1, by1) = stop_hit_box(&layout, geist(true));
    for (i, (a, b)) in without.data().chunks_exact(4).zip(hover_pix.data().chunks_exact(4)).enumerate() {
        if a != b {
            let px = (i % without.width() as usize) as f32 / scale;
            let py = (i / without.width() as usize) as f32 / scale;
            assert!(px >= bx0 && px <= bx1 && py >= by0 && py <= by1, "Stop pixels outside its box at {px},{py}");
        }
    }
    // Hovering the Stop button itself inverts it (solid white pill with black label).
    hover.stop_hovered = true;
    let pill_pix = paint_test(&hover);
    let white_in_box = |p: &Pixmap| -> u32 {
        Bounds::from_filter(p, |px| {
            px.alpha() > 200 && px.red() > 180
        })
        .count
    };
    assert!(white_in_box(&pill_pix) > white_in_box(&hover_pix), "hovered Stop shows the white pill");
    let (px0, py0, pw, ph) = stop_pill_bounds(&layout, geist(true));
    assert!(px0 > layout.fox_x + layout.fox_size && px0 + pw < layout.wave_x, "pill sits between fox and wave");
    assert!(py0 >= layout.row_y - 1.0 && py0 + ph <= layout.row_y + layout.row_h + 1.0);

    // When nothing can be stopped, Stop never draws even if the hover alpha is 1.
    let mut idle = base;
    idle.stop_alpha = 1.0;
    idle.visual.stop_active = false;
    let idle_pix = paint_test(&idle);
    let mut idle_no = base;
    idle_no.visual.stop_active = false;
    assert_eq!(idle_pix.data(), paint_test(&idle_no).data(), "Stop is not drawn when idle");

    // Mid-fade alpha blends rather than popping.
    let mut half = base;
    half.stop_alpha = 0.5;
    let half_pix = paint_test(&half);
    assert_ne!(half_pix.data(), without.data());
    assert_ne!(half_pix.data(), hover_pix.data());

    // Clicking the Stop box is only `Stop` while a task or the mic is active.
    let (scx, scy) = ((layout.stop_right + layout.stop_right - stop_text_width(geist(true))) * 0.5, layout.stop_cy);
    assert_eq!(hit_test(&layout, scx, scy, true, geist(true)), NotchHit::Stop);
    assert_eq!(hit_test(&layout, scx, scy, false, geist(true)), NotchHit::Shape);
    assert_eq!(hit_test(&layout, layout.fox_x + 8.0, layout.row_cy, true, geist(true)), NotchHit::Shape);
    assert_eq!(hit_test(&layout, layout.wave_x + 4.0, layout.row_cy, true, geist(true)), NotchHit::Shape);
    assert_eq!(hit_test(&layout, 2.0, 2.0, true, geist(true)), NotchHit::None);
}

#[test]
fn paint_hidden_rest_draws_only_the_hardware_notch_and_floating_rest_is_hidden() {
    let m = test_metrics();
    let rest = paint_test(&test_frame(0.0, 100, live_visual(0.0), sample_wave()));
    let (win_w, win_h) = window_size_pt(m);
    assert_eq!((rest.width(), rest.height()), ((win_w * 2.0) as u32, (win_h * 2.0) as u32));
    let notch_x0 = ((win_w - 179.0) * 0.5 * 2.0) as u32;
    let notch_x1 = notch_x0 + 179 * 2;
    for y in 0..rest.height() {
        for x in 0..rest.width() {
            let px = rest.pixel(x, y).unwrap();
            if px.alpha() > 0 {
                assert_eq!((px.red(), px.green(), px.blue()), (0, 0, 0), "rest shows only the notch");
                assert!(x >= notch_x0 && x < notch_x1 && y < 32 * 2, "opaque pixel outside the hardware notch at {x},{y}");
            }
        }
    }
    // Rest is static and ignores hover/time.
    let mut hovered = test_frame(0.0, 100, live_visual(1.25), sample_wave());
    hovered.stop_alpha = 1.0;
    hovered.stop_hovered = true;
    assert_eq!(rest.data(), paint_test(&hovered).data());

    // Reduce Motion fade at 0 also rests on the hardware notch only.
    let mut rm_zero = rest_frame_for_size(100);
    rm_zero.content_alpha = 0.0;
    assert_eq!(rest.data(), paint_test(&rm_zero).data());

    // Notchless floating rest: nothing painted (the host hides the panel).
    let floating = notch_metrics(ScreenMetrics::floating(24.0));
    let f_rest = NotchFrame {
        open: 0.0,
        shape_alpha: 1.0,
        content_alpha: 0.0,
        stop_alpha: 0.0,
        stop_hovered: false,
        visual: live_visual(0.0),
        wave: sample_wave(),
        size_pct: 100,
        px_scale: 2.0,
        metrics: floating,
        slot: SlotContent::EMPTY,
    };
    let f_pix = paint_test(&f_rest);
    assert!(f_pix.pixels().iter().all(|p| p.alpha() == 0), "floating rest is transparent");
}

#[cfg(test)]
fn rest_frame_for_size(size_pct: u8) -> NotchFrame<'static> {
    test_frame(0.0, size_pct, live_visual(0.0), sample_wave())
}

#[test]
fn paint_floating_and_reduce_motion_states() {
    let floating = notch_metrics(ScreenMetrics::floating(24.0));
    let (fw, fh) = window_size_pt(floating);
    assert_eq!((fw, fh), (351.0, 56.0));
    let open = notch_layout(floating, 1.0, 100);
    assert_eq!((open.w, open.h), (280.0, 44.0));
    assert_eq!(open.x, (351.0 - 280.0) * 0.5);
    assert_eq!((open.top_r, open.bottom_r), (TOP_R, BOTTOM_R));
    assert_eq!((open.row_h, open.row_cy), (28.0, 22.0));
    let mut f_frame = test_frame(1.0, 100, live_visual(0.35), sample_wave());
    f_frame.metrics = floating;
    let f_pix = paint_test(&f_frame);
    assert_eq!((f_pix.width(), f_pix.height()), ((fw * 2.0) as u32, (fh * 2.0) as u32));
    let opaque = Bounds::from_filter(&f_pix, |p| p.alpha() > 250);
    assert!(opaque.count > 1000);
    assert!(opaque.inside(open.x * 2.0 - 1.0, 0.0, (open.x + open.w) * 2.0 + 1.0, 88.0));
    // Floating pill body: 280 pt wide silhouette with 8 pt concave top flares → 264 pt straight
    // sides, 44 pt tall.
    let row = (open.row_cy * 2.0) as u32;
    let row_left = (0..f_pix.width()).find(|&x| f_pix.pixel(x, row).is_some_and(|p| p.alpha() > 250)).unwrap() as f32;
    let row_right = (0..f_pix.width()).rev().find(|&x| f_pix.pixel(x, row).is_some_and(|p| p.alpha() > 250)).unwrap() as f32;
    assert!(((open.x + open.top_r) * 2.0 - row_left).abs() <= 2.5, "floating left body edge {row_left}");
    assert!(((open.x + open.w - open.top_r) * 2.0 - 1.0 - row_right).abs() <= 2.5, "floating right body edge {row_right}");
    assert!(opaque.max_y as f32 <= 44.0 * 2.0 + 1.0, "floating height 44 pt");
    let content = Bounds::from_filter(&f_pix, |p| p.alpha() > 200 && p.red() > 180);
    assert!(content.min_x as f32 >= open.fox_x * 2.0 - 1.5);
    assert!(content.max_x as f32 <= (open.wave_x + open.wave_w) * 2.0 + 1.5);
    // Mid-open floating frame is masked to the growing pill (no content outside the shape).
    let mut f_mid = test_frame(0.5, 100, live_visual(0.35), sample_wave());
    f_mid.metrics = floating;
    f_mid.content_alpha = 1.0;
    let f_mid_pix = paint_test(&f_mid);
    let mid_layout = notch_layout(floating, 0.5, 100);
    let mid_opaque = Bounds::from_filter(&f_mid_pix, |p| p.alpha() > 30);
    assert!(mid_opaque.inside(mid_layout.x * 2.0, 0.0, (mid_layout.x + mid_layout.w) * 2.0, mid_layout.h * 2.0));

    // Reduce Motion paint: full-size shape cross-fading via opacity (no scaling geometry).
    let mut rm = test_frame(1.0, 100, live_visual(0.35), sample_wave());
    rm.shape_alpha = 0.5;
    rm.content_alpha = 0.5;
    let rm_pix = paint_test(&rm);
    // The hardware notch rect stays opaque black; the expanded shape and content cross-fade to
    // half opacity around it.
    let rm_layout = notch_layout(test_metrics(), 1.0, 100);
    let notch_x0 = ((rm_layout.window_w - rm_layout.notch_w) * 0.5 * 2.0).floor() as u32;
    let notch_x1 = (((rm_layout.window_w + rm_layout.notch_w) * 0.5) * 2.0).ceil() as u32;
    let notch_y1 = (rm_layout.notch_h * 2.0).ceil() as u32;
    let mut max_alpha = 0u8;
    for y in 0..rm_pix.height() {
        for x in 0..rm_pix.width() {
            let a = rm_pix.pixel(x, y).map_or(0, |p| p.alpha());
            if x >= notch_x0 && x < notch_x1 && y < notch_y1 {
                assert_eq!(a, 255, "physical notch stays opaque under Reduce Motion at {x},{y}");
            } else {
                max_alpha = max_alpha.max(a);
            }
        }
    }
    assert!(max_alpha > 110 && max_alpha <= 135, "half-faded overlay alpha {max_alpha}");
    let full = paint_test(&test_frame(1.0, 100, live_visual(0.35), sample_wave()));
    assert!(full.pixels().iter().map(|p| p.alpha()).max().unwrap_or(0) == 255);
    let lit_rm = rm_pix.pixels().iter().filter(|p| p.alpha() > 10).count();
    let lit_full = full.pixels().iter().filter(|p| p.alpha() > 10).count();
    assert!(lit_rm > 500 && lit_rm < lit_full + 200, "faded overlay still covers the full shape");
}

#[test]
fn paint_thinking_pulse_animates_the_same_bars() {
    let mut a = test_frame(1.0, 100, NotchVisual { mode: WaveMode::Pulse, seconds: 0.25, stop_active: true }, sample_wave());
    a.stop_alpha = 1.0;
    let mut b = a;
    b.visual.seconds = 1.05;
    let pa = paint_test(&a);
    let pb = paint_test(&b);
    assert_ne!(pa.data(), pb.data(), "thinking pulse animates");
    let layout = notch_layout(test_metrics(), 1.0, 100);
    let scale = 2.0;
    for (i, (ab, bb)) in pa.data().chunks_exact(4).zip(pb.data().chunks_exact(4)).enumerate() {
        if ab != bb {
            let px = (i % pa.width() as usize) as f32 / scale;
            let py = (i / pa.width() as usize) as f32 / scale;
            assert!(px >= layout.wave_x - 0.5 && px <= layout.wave_x + layout.wave_w + 0.5, "pulse diff only in wave x: {px}");
            assert!(py >= layout.row_y && py <= layout.row_y + layout.row_h, "pulse diff only in row y: {py}");
        }
    }
}

#[test]
fn hit_testing_and_click_through_follow_the_shape() {
    let m = test_metrics();
    let l = notch_layout(m, 1.0, 100);
    // Inside the shape.
    assert!(shape_contains(&l, l.x + l.w * 0.5, l.row_cy));
    assert!(shape_contains(&l, l.fox_x + 2.0, l.fox_y + 2.0));
    // Outside the shape (the fixed window is larger than the shape): clicks pass through.
    assert!(!shape_contains(&l, 1.0, 1.0));
    assert!(!shape_contains(&l, l.window_w - 1.0, 1.0));
    assert!(!shape_contains(&l, l.x - 1.0, 40.0));
    assert!(!shape_contains(&l, l.x + l.w + 1.0, 40.0));
    assert!(!shape_contains(&l, l.x + l.w * 0.5, l.h + 1.0));
    // Concave top corners are outside; bottom corners are rounded.
    assert!(!shape_contains(&l, l.x + 0.5, 0.5));
    assert!(!shape_contains(&l, l.x + 1.0, l.h - 0.5));
    assert!(!shape_contains(&l, l.x + l.w - 1.0, l.h - 0.5));
    assert!(shape_contains(&l, l.x + l.w * 0.5, l.h - 1.0));
    // At rest the published hit region is inactive, so even the notch rect passes clicks through.
    assert!(!hit_region_is_active(false, 1.0, &notch_layout(m, 1.0, 100)));
    assert!(!hit_region_is_active(true, 0.0, &l));
    assert!(hit_region_is_active(true, 1.0, &l));

    // The published hit region matches the analytic shape.
    let partial = notch_layout(m, 0.5, 100);
    let mut hit = ShapeHit {
        active: true,
        x: partial.x,
        y: partial.y,
        w: partial.w,
        h: partial.h,
        top_r: partial.top_r,
        bottom_r: partial.bottom_r,
    };
    assert!(hit_allows_point(&hit, partial.x + partial.w * 0.5, partial.row_cy));
    assert!(!hit_allows_point(&hit, 2.0, 2.0));
    assert!(!hit_allows_point(&hit, partial.x + partial.w * 0.5, partial.h + 2.0));
    hit.active = false;
    assert!(!hit_allows_point(&hit, partial.x + partial.w * 0.5, partial.row_cy));
}

#[test]
fn notch_hides_at_rest_and_shows_only_when_in_use() {
    let rest = NotchUse::default();
    assert!(!notch_in_use(rest));
    assert!(!notch_timer_should_run(rest), "a hidden resting notch runs no timer");
    let signals: [fn(&mut NotchUse); 7] = [
        |u| u.listening = true,
        |u| u.speaking = true,
        |u| u.running = true,
        |u| u.output_active = true,
        |u| u.cli_booting = true,
        |u| u.mic_feedback = true,
        |u| u.done = true,
    ];
    for signal in signals {
        let mut use_ = rest;
        signal(&mut use_);
        assert!(notch_in_use(use_));
        assert!(notch_timer_should_run(use_), "in-use notches animate their bars and timers");
    }
}

#[test]
fn reply_hold_extends_while_hovering_the_open_notch() {
    let now = Instant::now();
    let old = now - Duration::from_secs(5);
    assert!(!output_hold_fresh_at("Done.", Some(old), None, false, now));
    assert!(output_hold_fresh_at("Done.", Some(old), None, true, now));
    assert!(!output_hold_fresh_at("Done.", Some(old), Some(old), true, now));
    assert!(!output_hold_fresh_at("   ", Some(old), None, true, now));
    assert!(output_hold_fresh_at("Done.", Some(now), None, false, now));
    // The reply hold is 3 s after its last update: still visible at 2.9 s, hidden at 3.0 s.
    assert!(output_hold_fresh_at("Done.", Some(now), None, false, now + Duration::from_millis(2900)));
    assert!(!output_hold_fresh_at("Done.", Some(now), None, false, now + DONE_HOLD));
    assert!(output_hold_fresh_at("Done.", Some(now), None, true, now + DONE_HOLD));
}

#[test]
fn slot_text_stays_between_fox_and_wave_and_clear_of_stop_at_every_size() {
    let medium = geist(true);
    let notched = test_metrics();
    let floating = notch_metrics(ScreenMetrics::floating(24.0));
    for pct in [85u8, 100, 125] {
        let s = pct as f32 / 100.0;
        for m in [notched, floating] {
            let l = notch_layout(m, 1.0, pct);
            let (left, right) = text_slot_bounds(&l, false, medium);
            assert!((left - (l.fox_x + l.fox_size + SLOT_GAP * s)).abs() < 0.01, "{pct}% left");
            assert!((right - (l.wave_x - SLOT_GAP * s)).abs() < 0.01, "{pct}% right");
            assert!(left > l.fox_x + l.fox_size, "{pct}% clears fox");
            assert!(right < l.wave_x, "{pct}% clears wave");
            assert!(right - left > 100.0 * s, "{pct}% slot is usable");
            let body_left = l.x + l.top_r;
            let body_right = l.x + l.w - l.top_r;
            assert!(left >= body_left && right <= body_right, "{pct}% inside body");
            for x in [left, (left + right) * 0.5, right] {
                assert!(shape_contains(&l, x, l.row_cy), "{pct}% slot inside the shape");
            }
            // Hover Stop: the slot stops a full gap left of the pill (and of the Stop label).
            let (left_s, right_s) = text_slot_bounds(&l, true, medium);
            let (pill_x, _, _, _) = stop_pill_bounds(&l, medium);
            let stop_text_left = l.stop_right - stop_text_width(medium);
            assert_eq!(left_s, left);
            assert!(right_s <= pill_x - SLOT_GAP * s + 0.001, "{pct}% clears the Stop pill");
            assert!(right_s <= stop_text_left - SLOT_GAP * s + 0.001, "{pct}% clears the Stop label");
            assert!(right_s < right, "{pct}% Stop clamps the slot");
            assert!(right_s > left_s + 60.0, "{pct}% still fits text beside Stop");
            // Geist 12.5 pt scaled with the Size slider, centred on the 28 pt row.
            assert!((slot_text_px(&l) - 12.5 * s).abs() < 0.001);
            assert!((slot_text_px(&l) - 12.5).abs() <= 3.2);
            assert!((slot_baseline(&l) - (l.row_cy + SLOT_BASELINE * s)).abs() < 0.001);
            assert!(slot_baseline(&l) > l.row_y && slot_baseline(&l) < l.row_y + l.row_h);
        }
    }
}

#[test]
fn truncation_helpers_respect_width_keep_unicode_intact_and_mark_the_cut() {
    let medium = geist(true);
    let px = 12.5;
    // Empty / whitespace normalisation to one line.
    assert_eq!(truncate_head("", px, medium, 200.0), "");
    assert_eq!(truncate_tail("   \n\t ", px, medium, 200.0), "");
    assert_eq!(truncate_head("  hello\n  world  ", px, medium, 200.0), "hello world");
    assert_eq!(truncate_tail("  hello\n  world  ", px, medium, 200.0), "hello world");
    assert_eq!(truncate_head("line one\nline two\nline three", px, medium, 400.0), "line one line two line three");
    // Fits: unchanged.
    let short = "Opened TextEdit";
    assert_eq!(truncate_head(short, px, medium, 200.0), short);
    assert_eq!(truncate_tail(short, px, medium, 200.0), short);
    // Head truncation keeps the start; tail truncation keeps the newest end.
    let long = "Opened TextEdit, wrote a short note and saved it to your Desktop folder";
    let limit = 120.0;
    let head = truncate_head(long, px, medium, limit);
    assert!(head.ends_with('…') && head.starts_with("Opened TextEdit"), "{head:?}");
    assert!(measure_text(&head, px, medium) <= limit + 0.001);
    let tail = truncate_tail(long, px, medium, limit);
    assert!(tail.starts_with('…') && tail.ends_with("Desktop folder"), "{tail:?}");
    assert!(measure_text(&tail, px, medium) <= limit + 0.001);
    // Unicode / emoji: valid UTF-8, cuts on cluster boundaries, never overflows.
    let uni = "Résumé — café 👨‍👩‍👧‍👦 famille très longue avec des accents éàü et un drapeau 🇮🇳 à la fin";
    let fns: [fn(&str, f32, Option<&Font>, f32) -> String; 2] = [truncate_head, truncate_tail];
    for f in fns {
        for lim in [40.0f32, 80.0, 140.0, 260.0, 700.0] {
            let out = f(uni, 14.0, medium, lim);
            assert!(std::str::from_utf8(out.as_bytes()).is_ok());
            assert!(measure_text(&out, 14.0, medium) <= lim + 0.001, "fits {lim}: {out:?}");
            if measure_text(uni, 14.0, medium) > lim && !out.is_empty() {
                assert!(out.ends_with('…') || out.starts_with('…'), "cut marker on {out:?}");
            }
        }
    }
    // A cut inside a ZWJ family emoji never leaves half of it: the whole emoji is kept or dropped.
    let fam = "a👨‍👩‍👧‍👦b";
    let fam_w = measure_text("👨‍👩‍👧‍👦", 14.0, medium);
    let cut = truncate_head(fam, 14.0, medium, measure_text("a", 14.0, medium) + fam_w * 0.5 + measure_text("…", 14.0, medium));
    assert_eq!(cut, "a…", "partial emoji cluster is never emitted");
    // Combining marks stay attached to their base letter.
    let acc = "re\u{301}sume\u{301}";
    let acc_w = measure_text(acc, 14.0, medium);
    let cut_acc = truncate_head(acc, 14.0, medium, acc_w - 0.5);
    assert!(!cut_acc.contains('\u{301}') || cut_acc.contains("e\u{301}"), "combining mark kept with base: {cut_acc:?}");
    // Very narrow slots never overflow.
    assert_eq!(truncate_head(long, px, medium, 2.0), "");
    assert_eq!(truncate_tail(long, px, medium, 1.0), "");
    // A limit that only fits the ellipsis returns just it.
    let ell = measure_text("…", px, medium);
    assert_eq!(truncate_head(long, px, medium, ell), "…");
    assert_eq!(truncate_tail(long, px, medium, ell), "…");
}

#[test]
fn slot_priority_prefers_speech_over_reply_over_done() {
    let sig = |listening: bool,
               partial: &'static str,
               running: bool,
               fallback: &'static str,
               reply: Option<&'static str>,
               done: bool| SlotSignals { listening, partial, running, fallback, reply, done };

    // Live speech beats a reply and Done.
    let c = select_slot(sig(true, "play some tamil songs", false, "", Some("Opened YouTube."), true));
    assert_eq!(c, SlotContent { kind: SlotKind::Speech, text: "play some tamil songs" });
    // Reply shows when not speaking, even if Done is pending.
    let c = select_slot(sig(false, "", false, "", Some("Opened YouTube."), true));
    assert_eq!(c, SlotContent { kind: SlotKind::Reply, text: "Opened YouTube." });
    // A blank partial transcript does not hide the reply.
    let c = select_slot(sig(true, "   ", true, "goal", Some("Opened YouTube."), false));
    assert_eq!(c.kind, SlotKind::Reply);
    // When speech clears, the reply (if any) shows again.
    let c = select_slot(sig(false, "", true, "goal", Some("Opened YouTube."), false));
    assert_eq!(c.kind, SlotKind::Reply);
    // Done only when finished with nothing else to show (stale goal ignored once finished).
    let c = select_slot(sig(false, "", false, "stale goal", None, true));
    assert_eq!(c, SlotContent { kind: SlotKind::Done, text: "Done" });
    // Nothing: empty slot, no placeholder or label.
    assert_eq!(select_slot(sig(false, "", false, "", None, false)), SlotContent::EMPTY);
    // Done never shows while the task is still running or while listening.
    assert_eq!(select_slot(sig(false, "", true, "", None, true)).kind, SlotKind::Empty);
    assert_eq!(select_slot(sig(true, "", false, "", None, true)).kind, SlotKind::Empty);
    // While a task starts, the recognised goal stays visible until a reply appears.
    let c = select_slot(sig(false, "", true, "open TextEdit", None, false));
    assert_eq!(c, SlotContent { kind: SlotKind::Speech, text: "open TextEdit" });
    let c = select_slot(sig(false, "", true, "open TextEdit", Some("Opening TextEdit…"), false));
    assert_eq!(c, SlotContent { kind: SlotKind::Reply, text: "Opening TextEdit…" });
    // Live speech beats the goal fallback while running.
    let c = select_slot(sig(true, "actually make it a list", true, "open TextEdit", None, false));
    assert_eq!(c.text, "actually make it a list");
    // Whitespace-only reply/partial/fallback fall through cleanly.
    let c = select_slot(sig(true, " \n ", true, "  ", Some("   "), true));
    assert_eq!(c.kind, SlotKind::Empty);
}

#[test]
fn frame_slot_tracks_voice_and_agent_state_and_clears_when_dismissed() {
    let mut voice = VoiceUiState::default();
    let mut live = LiveStatus::default();
    // Idle: empty slot.
    assert_eq!(frame_slot(&voice, &live, false, false, false).kind, SlotKind::Empty);
    // Listening with a partial transcript -> spoken words.
    voice.partial_transcript = "add it to my watch".into();
    let c = frame_slot(&voice, &live, true, false, false);
    assert_eq!((c.kind, c.text), (SlotKind::Speech, "add it to my watch"));
    // Listening stops: partial cleared and no task yet -> nothing stale, no Done for an idle tap.
    voice.partial_transcript.clear();
    voice.last_heard = "add it to my watch later".into();
    assert_eq!(frame_slot(&voice, &live, false, false, false).kind, SlotKind::Empty);
    // Task running: recognised goal stays visible until a reply appears.
    live.running = true;
    live.goal = "add it to my watch later".into();
    let c = frame_slot(&voice, &live, false, false, false);
    assert_eq!((c.kind, c.text), (SlotKind::Speech, "add it to my watch later"));
    // Streaming draft reply beats the goal while running.
    live.draft_text = "Opening YouTube and adding the video".into();
    let c = frame_slot(&voice, &live, false, false, false);
    assert_eq!((c.kind, c.text), (SlotKind::Reply, "Opening YouTube and adding the video"));
    // User talks over the run: live speech wins again.
    voice.partial_transcript = "wait make it the second one".into();
    let c = frame_slot(&voice, &live, true, false, false);
    assert_eq!((c.kind, c.text), (SlotKind::Speech, "wait make it the second one"));
    voice.partial_transcript.clear();
    // Reply published and fresh (output_active) -> reply; speech cleared reveals it.
    live.draft_text.clear();
    live.running = false;
    live.output_text = "Added it to Watch later.".into();
    let c = frame_slot(&voice, &live, false, true, false);
    assert_eq!((c.kind, c.text), (SlotKind::Reply, "Added it to Watch later."));
    // Output dismissed/expired: no stale reply text.
    assert_eq!(frame_slot(&voice, &live, false, false, false).kind, SlotKind::Empty);
    // Finished with nothing to show -> "Done".
    let c = frame_slot(&voice, &live, false, false, true);
    assert_eq!((c.kind, c.text), (SlotKind::Done, "Done"));
}

#[test]
fn finish_hold_shows_done_for_three_seconds_then_hides() {
    let t0 = Instant::now();
    let mut f = FinishHold::default();
    // Idle (never ran): no Done.
    assert!(!f.step(t0, false, false, false));
    assert!(!f.done_due(t0, false, false, false));
    // While running: no Done.
    assert!(!f.step(t0, true, false, false));
    assert!(!f.done_due(t0, true, false, false));
    assert!(!f.step(t0 + Duration::from_secs(5), true, false, false));
    // Run finishes: the 3 s Done window starts.
    let end = t0 + Duration::from_secs(6);
    assert!(f.step(end, false, false, false));
    assert!(f.done_due(end, false, false, false), "Done shown on completion");
    assert!(f.step(end + Duration::from_millis(2999), false, false, false));
    assert!(f.done_due(end + Duration::from_millis(2999), false, false, false));
    // At 3 s the window closes: nothing keeps the notch open, so it hides.
    assert!(!f.step(end + DONE_HOLD, false, false, false));
    assert!(!f.done_due(end + DONE_HOLD, false, false, false));
    assert!(!f.step(end + DONE_HOLD + Duration::from_millis(50), false, false, false));
    assert_eq!(DONE_HOLD, Duration::from_secs(3), "Done holds for 3 s");

    // Done waits until the task is truly finished: not listening, not CLI-booting.
    let mut f = FinishHold::default();
    f.step(end, true, false, false);
    assert!(!f.step(end, false, true, false), "waiting for the mic to close");
    assert!(!f.done_due(end, false, true, false));
    assert!(!f.step(end + Duration::from_secs(1), false, false, true), "waiting for CLI boot");
    assert!(!f.done_due(end + Duration::from_secs(1), false, false, true));
    let start = end + Duration::from_secs(2);
    assert!(f.step(start, false, false, false));
    assert!(f.done_due(start, false, false, false));
    assert!(!f.step(start + DONE_HOLD, false, false, false));

    // Starting another task clears the completed state (no Done during the new run).
    let mut f = FinishHold::default();
    f.step(end, true, false, false);
    assert!(f.step(end + Duration::from_secs(1), false, false, false));
    assert!(!f.step(end + Duration::from_secs(2), true, false, false), "new run starts");
    assert!(!f.done_due(end + Duration::from_secs(2), true, false, false));
}

#[test]
fn reply_or_speech_within_the_done_window_takes_over_and_hides_after_its_own_hold() {
    let t0 = Instant::now();
    let mut f = FinishHold::default();
    f.step(t0, true, false, false);
    let end = t0 + Duration::from_secs(3);
    assert!(f.step(end, false, false, false));
    // A reply arrives 1 s into the Done window: it replaces Done and gets 3 s of its own.
    let reply_at = end + Duration::from_secs(1);
    let fresh = |now: Instant| output_hold_fresh_at("Opened it.", Some(reply_at), None, false, now);
    assert!(fresh(reply_at) && fresh(reply_at + Duration::from_millis(2999)));
    f.observe_reply(reply_at, fresh(reply_at));
    assert!(!f.done_due(reply_at, false, false, false), "reply (not Done) is shown");
    assert!(!fresh(reply_at + DONE_HOLD), "reply hides 3 s after it stops updating");
    f.step(reply_at + DONE_HOLD, false, false, false);
    assert!(!f.done_due(reply_at + DONE_HOLD, false, false, false), "Done does not flash back after the reply");

    // A reply already present when the run completes is shown instead of Done and holds 3 s.
    let mut f2 = FinishHold::default();
    f2.step(t0, true, false, false);
    let end2 = t0 + Duration::from_secs(4);
    f2.step(end2, false, false, false);
    f2.observe_reply(end2, output_hold_fresh_at("Done reply", Some(end2), None, false, end2));
    assert!(!f2.done_due(end2, false, false, false), "reply present at completion wins over Done");
    assert!(output_hold_fresh_at("Done reply", Some(end2), None, false, end2 + Duration::from_millis(2999)));
    assert!(!output_hold_fresh_at("Done reply", Some(end2), None, false, end2 + DONE_HOLD));
    f2.step(end2 + DONE_HOLD, false, false, false);
    assert!(!f2.done_due(end2 + DONE_HOLD, false, false, false));

    // Speech during the Done window takes the slot over; Done does not flash back when it ends.
    let mut f3 = FinishHold::default();
    f3.step(t0, true, false, false);
    let end3 = t0 + Duration::from_secs(5);
    assert!(f3.step(end3, false, false, false));
    let speak_at = end3 + Duration::from_millis(500);
    assert!(f3.step(speak_at, false, true, false), "listening keeps the window open");
    f3.observe_speech(speak_at, true);
    assert!(!f3.done_due(speak_at, false, true, false), "spoken words, not Done");
    let stop_at = speak_at + Duration::from_secs(1);
    assert!(!f3.done_due(stop_at, false, false, false), "Done does not flash back after speech");
}

#[test]
fn completion_flow_shows_done_for_three_seconds_then_hides_the_notch() {
    // Mirrors the tick + render selection for each scenario: expanded (notch visible) + slot text.
    let tick = |f: &mut FinishHold,
                live: &LiveStatus,
                voice: &VoiceUiState,
                listening: bool,
                output_updated_at: Option<Instant>,
                now: Instant|
     -> (bool, SlotKind, String) {
        let out_active = output_hold_fresh_at(&live.output_text, output_updated_at, None, false, now);
        let done_hold = f.step(now, live.running, listening, false);
        f.observe_reply(now, done_hold && !live.running && out_active);
        f.observe_speech(now, done_hold && listening && !voice.partial_transcript.trim().is_empty());
        let done = f.done_due(now, live.running, listening, false);
        let slot = frame_slot(voice, live, listening, out_active, done);
        let use_state = NotchUse {
            listening,
            speaking: listening,
            running: live.running,
            output_active: out_active,
            output_timer: out_active,
            cli_booting: false,
            mic_feedback: false,
            done,
        };
        (notch_in_use(use_state), slot.kind, slot.text.to_string())
    };
    let voice = VoiceUiState::default();
    let t0 = Instant::now();

    // A: nothing arrives -> "Done" for 3 s, then the notch hides.
    let mut f = FinishHold::default();
    let mut live = LiveStatus { running: true, ..Default::default() };
    let (expanded, kind, _text) = tick(&mut f, &live, &voice, false, None, t0);
    assert!(expanded && kind == SlotKind::Empty, "no Done while still running");
    live.running = false;
    let end = t0 + Duration::from_secs(2);
    let (expanded, kind, text) = tick(&mut f, &live, &voice, false, None, end);
    assert!(expanded, "notch stays open after the run finishes");
    assert_eq!((kind, text.as_str()), (SlotKind::Done, "Done"), "Done shown on completion");
    let (expanded, kind, _) = tick(&mut f, &live, &voice, false, None, end + Duration::from_millis(2999));
    assert!(expanded && kind == SlotKind::Done, "Done holds for 3 s");
    let (expanded, kind, _) = tick(&mut f, &live, &voice, false, None, end + DONE_HOLD);
    assert!(!expanded && kind == SlotKind::Empty, "notch hides when the 3 s Done hold ends");

    // B: reply arrives inside the Done window -> shows reply, hides 3 s after it stops updating.
    let mut f = FinishHold::default();
    let mut live = LiveStatus { running: true, ..Default::default() };
    tick(&mut f, &live, &voice, false, None, t0);
    live.running = false;
    let end = t0 + Duration::from_secs(2);
    assert_eq!(tick(&mut f, &live, &voice, false, None, end).1, SlotKind::Done);
    let reply_at = end + Duration::from_millis(1500);
    live.output_text = "Opened TextEdit.".into();
    let (expanded, kind, text) = tick(&mut f, &live, &voice, false, Some(reply_at), reply_at);
    assert!(expanded && kind == SlotKind::Reply && text == "Opened TextEdit.", "reply takes over from Done");
    let (expanded, kind, _) = tick(&mut f, &live, &voice, false, Some(reply_at), reply_at + Duration::from_millis(2999));
    assert!(expanded && kind == SlotKind::Reply, "reply stays readable for 3 s");
    let (expanded, kind, _) = tick(&mut f, &live, &voice, false, Some(reply_at), reply_at + DONE_HOLD);
    assert!(!expanded && kind == SlotKind::Empty, "notch hides 3 s after the reply stops updating");

    // C: reply already present at completion -> reply (not Done), hides 3 s later.
    let mut f = FinishHold::default();
    let mut live = LiveStatus { running: true, ..Default::default() };
    tick(&mut f, &live, &voice, false, None, t0);
    live.running = false;
    live.output_text = "Saved your note.".into();
    let end = t0 + Duration::from_secs(2);
    let (expanded, kind, text) = tick(&mut f, &live, &voice, false, Some(end), end);
    assert!(expanded && kind == SlotKind::Reply && text == "Saved your note.");
    let (expanded, kind, _) = tick(&mut f, &live, &voice, false, Some(end), end + Duration::from_millis(2999));
    assert!(expanded && kind == SlotKind::Reply);
    let (expanded, kind, _) = tick(&mut f, &live, &voice, false, Some(end), end + DONE_HOLD);
    assert!(!expanded && kind == SlotKind::Empty, "no Done flash after a completed reply");

    // D: person speaks during the Done window -> spoken words win, Done does not flash back.
    let mut f = FinishHold::default();
    let mut live = LiveStatus { running: true, ..Default::default() };
    tick(&mut f, &live, &voice, false, None, t0);
    live.running = false;
    let end = t0 + Duration::from_secs(2);
    assert_eq!(tick(&mut f, &live, &voice, false, None, end).1, SlotKind::Done);
    let mut voice_speak = VoiceUiState::default();
    voice_speak.partial_transcript = "wait open notes too".into();
    let (expanded, kind, text) = tick(&mut f, &live, &voice_speak, true, None, end + Duration::from_millis(500));
    assert!(expanded && kind == SlotKind::Speech && text == "wait open notes too");
    voice_speak.partial_transcript.clear();
    let (expanded, kind, _) = tick(&mut f, &live, &voice_speak, false, None, end + Duration::from_secs(1));
    assert!(!expanded && kind == SlotKind::Empty, "Done stays gone once speech took over");

    // E: no Done while listening; the 3 s window only starts once listening stops.
    let mut f = FinishHold::default();
    let mut live = LiveStatus { running: true, ..Default::default() };
    tick(&mut f, &live, &voice, false, None, t0);
    live.running = false;
    let end = t0 + Duration::from_secs(2);
    let (expanded, kind, _) = tick(&mut f, &live, &voice, true, None, end);
    assert!(expanded && kind == SlotKind::Empty, "no Done while listening");
    let quiet = end + Duration::from_secs(1);
    let (expanded, kind, _) = tick(&mut f, &live, &voice, false, None, quiet);
    assert!(expanded && kind == SlotKind::Done);
    let (expanded, kind, _) = tick(&mut f, &live, &voice, false, None, quiet + DONE_HOLD);
    assert!(!expanded && kind == SlotKind::Empty, "hides 3 s after listening stops with no reply");
}

#[test]
fn text_slot_paints_inside_the_row_without_overlap_or_size_change() {
    let medium = geist(true);
    let notched = test_metrics();
    let floating = notch_metrics(ScreenMetrics::floating(24.0));
    let long_reply = "Opened TextEdit, created a new note called Ideas, typed your three bullet points and saved it to your Desktop folder so you can find it later.";
    let long_speech = "hey rashy can you open my downloads folder and find the invoice pdf from last month then email it to my accountant please";
    let scale = 2.0;
    for pct in [85u8, 100, 125] {
        for m in [notched, floating] {
            let l = notch_layout(m, 1.0, pct);
            let base = frame_for(m, 1.0, pct, live_visual(0.35), sample_wave());
            let empty = paint_test(&base);
            let slot_w = l.text_right - l.text_left;
            assert!(slot_w > 100.0);
            // Every slot kind paints its text inside the slot box and the row, never on the fox,
            // the waveform or outside the shape.
            for (kind, text) in [
                (SlotKind::Reply, long_reply),
                (SlotKind::Speech, long_speech),
                (SlotKind::Done, DONE_TEXT),
            ] {
                let frame = with_slot(base, kind, text);
                let pix = paint_test(&frame);
                assert_eq!((pix.width(), pix.height()), (empty.width(), empty.height()), "no size change from slot text");
                let (bounds, count) = diff_bounds(&empty, &pix, scale);
                let (x0, y0, x1, y1) = bounds.expect("slot text paints pixels");
                assert!(count > 30, "{pct}% {kind:?}: too few text pixels {count}");
                let (left, right) = text_slot_bounds(&l, false, medium);
                assert!(x0 >= left - 1.5, "{pct}% {kind:?}: text starts at {x0} before slot left {left}");
                assert!(x1 <= right + 1.5, "{pct}% {kind:?}: text ends at {x1} past slot right {right}");
                assert!(y0 >= l.row_y - 1.0 && y1 <= l.row_y + l.row_h + 1.0, "{pct}% {kind:?}: text outside row");
                // Text never bleeds into the fox or waveform squares.
                assert!(x0 > l.fox_x + l.fox_size && x1 < l.wave_x);
                // Truncation keeps the rendered text within the slot width, cutting with "…".
                let shown = match kind {
                    SlotKind::Speech => truncate_tail(text, slot_text_px(&l), medium, slot_w),
                    _ => truncate_head(text, slot_text_px(&l), medium, slot_w),
                };
                assert!(measure_text(&shown, slot_text_px(&l), medium) <= slot_w + 0.75, "{pct}% {kind:?}: {shown:?} overflows");
                if kind != SlotKind::Done {
                    assert!(shown.ends_with('…') || shown.starts_with('…'), "{pct}% {kind:?}: cut marker missing on {shown:?}");
                } else {
                    assert_eq!(shown, "Done");
                }
            }
            // Head (reply) and tail (speech) truncation of the same source give different pixels.
            let head_pix = paint_test(&with_slot(base, SlotKind::Reply, long_reply));
            let speech_pix = paint_test(&with_slot(base, SlotKind::Speech, long_speech));
            assert_ne!(head_pix.data(), empty.data());
            assert_ne!(speech_pix.data(), empty.data());

            // Hover Stop + text: the slot clamps before the pill and the Stop pill/label still paint.
            let mut stop = with_slot(base, SlotKind::Reply, long_reply);
            stop.stop_alpha = 1.0;
            stop.stop_hovered = true;
            let stop_empty = {
                let mut f = base;
                f.stop_alpha = 1.0;
                f.stop_hovered = true;
                paint_test(&f)
            };
            let stop_pix = paint_test(&stop);
            let (sb, scount) = diff_bounds(&stop_empty, &stop_pix, scale);
            let (sx0, sy0, sx1, sy1) = sb.expect("text painted beside Stop");
            assert!(scount > 20);
            let (slot_l, slot_r_stop) = text_slot_bounds(&l, true, medium);
            let (pill_x, _, _, _) = stop_pill_bounds(&l, medium);
            assert!(sx0 >= slot_l - 1.5, "{pct}% text starts before the clamped slot: {sx0} < {slot_l}");
            assert!(sx1 <= slot_r_stop + 1.5, "{pct}% text overlaps Stop pill: {sx1} > {slot_r_stop}");
            assert!(sx1 < pill_x - 0.5, "{pct}% text reaches Stop pill at {pill_x}");
            assert!(sy0 >= l.row_y - 1.0 && sy1 <= l.row_y + l.row_h + 1.0);
            // White content stays inside its usual row bounds (fox left .. waveform right).
            let row_white = Bounds::from_filter(&stop_pix, |p| p.alpha() > 200 && p.red() > 180);
            assert!(row_white.min_x as f32 >= (l.fox_x - 1.5) * scale);
            assert!(row_white.max_x as f32 <= (l.wave_x + l.wave_w + 1.5) * scale);

            // Size never changes: identical fixed window, identical target shape, identical opaque bounds.
            let (tw, th) = target_size(m, l.size);
            assert_eq!((l.target_w, l.target_h), (tw, th));
            assert_eq!(l.window_w, notch_layout(m, 0.0, pct).window_w);
            assert_eq!(l.window_h, notch_layout(m, 0.0, pct).window_h);
            let opaque_empty = Bounds::from_filter(&empty, |p| p.alpha() > 250);
            let opaque_text = Bounds::from_filter(&stop_pix, |p| p.alpha() > 250);
            assert_eq!(
                (opaque_empty.min_x, opaque_empty.min_y, opaque_empty.max_x, opaque_empty.max_y),
                (opaque_text.min_x, opaque_text.min_y, opaque_text.max_x, opaque_text.max_y),
                "{pct}% slot text must not grow the shape"
            );
        }
    }
    // The design size is exactly the 300 × 60 pt notch at 100% (and unchanged floating 280 × 44).
    let l = notch_layout(notched, 1.0, 100);
    assert_eq!((l.target_w, l.target_h), (BASE_TOTAL_W, 60.0));
    let f = notch_layout(floating, 1.0, 100);
    assert_eq!((f.target_w, f.target_h), (FLOATING_W, FLOATING_H));
}

#[test]
fn slot_text_fades_with_the_shape_mid_open_and_in_reduce_motion() {
    let long_reply = "Opened TextEdit, created a new note called Ideas, typed your three bullet points and saved it to your Desktop folder.";
    // Mid-open (masked layer): text never paints outside the growing shape.
    let mut mid = with_slot(frame_for(test_metrics(), 0.6, 100, pulse_visual(), sample_wave()), SlotKind::Reply, long_reply);
    mid.content_alpha = 1.0;
    let pix = paint_test(&mid);
    let l = notch_layout(test_metrics(), 0.6, 100);
    let white = Bounds::from_filter(&pix, |p| p.red() > 120 && p.alpha() > 80);
    assert!(white.count > 20, "slot text still visible mid-open");
    assert!(white.min_x as f32 >= l.x * 2.0 - 1.0);
    assert!(white.max_x as f32 <= (l.x + l.w) * 2.0 + 1.0);
    assert!(white.max_y as f32 <= l.h * 2.0 + 1.0);
    for (x, y) in [
        (white.min_x as f32 / 2.0, white.min_y as f32 / 2.0),
        (white.max_x as f32 / 2.0, white.max_y as f32 / 2.0),
    ] {
        assert!(shape_contains(&l, x, y), "mid-open text outside shape at {x},{y}");
    }
    // Reduce Motion: content cross-fades with the shape as one layer (no full-strength text).
    let done = with_slot(test_frame(1.0, 100, rest_visual(), sample_wave()), SlotKind::Done, DONE_TEXT);
    let full = paint_test(&done);
    assert!(full.pixels().iter().any(|p| p.red() > 240 && p.alpha() > 240), "Done is pure white at rest hold");
    let mut rm = done;
    rm.shape_alpha = 0.5;
    rm.content_alpha = 0.5;
    let faded = paint_test(&rm);
    let max_red = faded.pixels().iter().map(|p| p.red()).max().unwrap_or(0);
    assert!(max_red > 90 && max_red <= 140, "Reduce Motion cross-fades text with the shape: max red {max_red}");
}

#[test]
fn hidden_rest_and_after_hold_states_paint_no_text() {
    // Once the hold ends the shape returns to rest and no stale text remains, even if the slot
    // fields still hold a reply/Done string.
    let rest = with_slot(test_frame(0.0, 100, live_visual(0.0), sample_wave()), SlotKind::Reply, "stale reply");
    let pix = paint_test(&rest);
    let empty_rest = paint_test(&test_frame(0.0, 100, live_visual(0.0), sample_wave()));
    assert_eq!(pix.data(), empty_rest.data(), "rest shows only the hardware notch, never text");
    // Floating rest is fully hidden (transparent) regardless of slot content.
    let floating = notch_metrics(ScreenMetrics::floating(24.0));
    let mut f_rest = with_slot(frame_for(floating, 0.0, 100, rest_visual(), sample_wave()), SlotKind::Done, DONE_TEXT);
    f_rest.content_alpha = 0.0;
    let f_pix = paint_test(&f_rest);
    assert!(f_pix.pixels().iter().all(|p| p.alpha() == 0), "floating rest hidden after the hold");
    // A closing frame with content faded to zero paints no text either.
    let mut closing = with_slot(frame_for(test_metrics(), 1.0, 100, rest_visual(), sample_wave()), SlotKind::Done, DONE_TEXT);
    closing.content_alpha = 0.0;
    let closing_pix = paint_test(&closing);
    let empty_closing = {
        let mut f = frame_for(test_metrics(), 1.0, 100, rest_visual(), sample_wave());
        f.content_alpha = 0.0;
        paint_test(&f)
    };
    assert_eq!(closing_pix.data(), empty_closing.data(), "faded content drops the text with the row");
}

#[test]
fn tray_menu_opens_or_quits_and_ignores_dismissal() {
    let run = |id| {
        let (open, quit) = (AtomicBool::new(false), AtomicBool::new(false));
        if let Some(command) = TrayCommand::from_id(id) {
            command.signal(&open, &quit);
        }
        (open.into_inner(), quit.into_inner())
    };
    assert_eq!(run(TrayCommand::Open.id()), (true, false));
    assert_eq!(run(TrayCommand::Quit.id()), (false, true));
    assert_eq!(run(0), (false, false), "0 means the menu was dismissed");
}

/// Deterministic preview frames for `rashy snap --tab notch --out <png>`.
pub fn preview(path: &str) -> Result<()> {
    let regular = geist(false);
    let medium = geist(true);
    let metrics = NotchMetrics::fallback();
    let floating = notch_metrics(ScreenMetrics::floating(24.0));
    let stem = path.trim_end_matches(".png");
    let px_scale = 2.0;
    let wave = sample_wave();
    let silent = [0.0f32; 16];
    let live = live_visual(0.35);
    let pulse = NotchVisual { mode: WaveMode::Pulse, seconds: 0.35, stop_active: true };
    let rest = NotchVisual { mode: WaveMode::Rest, seconds: 0.6, stop_active: false };

    let make = |open: f32,
                shape_alpha: f32,
                content_alpha: f32,
                stop_alpha: f32,
                stop_hovered: bool,
                visual: NotchVisual,
                levels: [f32; 16],
                size_pct: u8,
                m: NotchMetrics| NotchFrame {
        open,
        shape_alpha,
        content_alpha,
        stop_alpha,
        stop_hovered,
        visual,
        wave: levels,
        size_pct,
        px_scale,
        metrics: m,
        slot: SlotContent::EMPTY,
    };
    let save = |suffix: &str, frame: &NotchFrame<'_>| -> Result<()> {
        let file = if suffix.is_empty() { path.to_string() } else { format!("{stem}-{suffix}.png") };
        paint_notch(frame, regular, medium)
            .ok_or_else(|| anyhow!("Could not paint {suffix}"))?
            .save_png(file)?;
        Ok(())
    };

    // Slot texts: a live partial that fits, one that must tail-truncate with "…", Rashy's
    // streaming/final replies (head-truncated), the recognised goal while a task runs and "Done".
    let partial_fit = "play some tamil songs on youtube";
    let partial_long = "hey rashy can you open my downloads folder and find the invoice pdf from last month then email it to my accountant please";
    let speaking_text = "and then send it to my accountant today";
    let goal_text = "open TextEdit and write a short thank you note";
    let streaming_reply = "Opening TextEdit and typing a short thank-you note for the team…";
    let reply_short = "Wrote your note in TextEdit.";
    let reply_long = "Opened TextEdit, created a new note called Ideas, typed your three bullet points and saved it to your Desktop folder so you can find it later.";

    // Main image: listening at 100% with live microphone levels and the spoken words in the slot.
    let listening = with_slot(
        make(1.0, 1.0, 1.0, 0.0, false, live, wave, 100, metrics),
        SlotKind::Speech,
        partial_fit,
    );
    save("", &listening)?;
    save("listening", &listening)?;
    save("listening-silent", &make(1.0, 1.0, 1.0, 0.0, false, live, silent, 100, metrics))?;
    save(
        "speaking",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, live_visual(0.8), wave, 100, metrics), SlotKind::Speech, speaking_text),
    )?;
    save("thinking-pulse", &make(1.0, 1.0, 1.0, 0.0, false, pulse, silent, 100, metrics))?;
    save("thinking-pulse-b", &make(1.0, 1.0, 1.0, 0.0, false, NotchVisual { seconds: 1.15, ..pulse }, silent, 100, metrics))?;
    save("done-rest", &make(1.0, 1.0, 1.0, 0.0, false, rest, silent, 100, metrics))?;
    save("hover-stop", &make(1.0, 1.0, 1.0, 1.0, false, live, wave, 100, metrics))?;
    save("hover-stop-button", &make(1.0, 1.0, 1.0, 1.0, true, live, wave, 100, metrics))?;
    save("thinking-hover-stop", &make(1.0, 1.0, 1.0, 1.0, false, pulse, silent, 100, metrics))?;
    save("hidden-rest", &make(0.0, 1.0, 0.0, 0.0, false, live, silent, 100, metrics))?;
    save("hidden-rest-hover", &make(0.0, 1.0, 0.0, 1.0, false, live, wave, 100, metrics))?;

    // Text slot states: all the same 300 × 60 pt shape with the same single row.
    save(
        "slot-listening-fits",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, live, wave, 100, metrics), SlotKind::Speech, partial_fit),
    )?;
    save(
        "slot-listening-overflow",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, live, wave, 100, metrics), SlotKind::Speech, partial_long),
    )?;
    save(
        "slot-speaking-live",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, live_visual(0.8), wave, 100, metrics), SlotKind::Speech, speaking_text),
    )?;
    save(
        "slot-running-goal",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, pulse, silent, 100, metrics), SlotKind::Speech, goal_text),
    )?;
    save(
        "slot-running-streaming-reply",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, pulse, silent, 100, metrics), SlotKind::Reply, streaming_reply),
    )?;
    save(
        "slot-done",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, rest, silent, 100, metrics), SlotKind::Done, DONE_TEXT),
    )?;
    save(
        "slot-reply",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, rest, silent, 100, metrics), SlotKind::Reply, reply_short),
    )?;
    save(
        "slot-reply-long",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, rest, silent, 100, metrics), SlotKind::Reply, reply_long),
    )?;
    save(
        "slot-hover-stop",
        &with_slot(make(1.0, 1.0, 1.0, 1.0, false, live, wave, 100, metrics), SlotKind::Speech, partial_long),
    )?;
    save(
        "slot-hover-stop-button",
        &with_slot(make(1.0, 1.0, 1.0, 1.0, true, live, wave, 100, metrics), SlotKind::Speech, partial_long),
    )?;
    save(
        "slot-thinking-hover-stop",
        &with_slot(make(1.0, 1.0, 1.0, 1.0, false, pulse, silent, 100, metrics), SlotKind::Reply, streaming_reply),
    )?;
    save(
        "slot-after-reply-hidden",
        &with_slot(make(0.0, 1.0, 0.0, 0.0, false, rest, silent, 100, metrics), SlotKind::Reply, reply_short),
    )?;

    // Sizes: 85%, 100% and 125% listening (plus hover at the ends) with the text slot too.
    for pct in [85u8, 100, 125] {
        save(&format!("size-{pct:03}-listening"), &make(1.0, 1.0, 1.0, 0.0, false, live, wave, pct, metrics))?;
        save(&format!("size-{pct:03}-hover-stop"), &make(1.0, 1.0, 1.0, 1.0, false, live, wave, pct, metrics))?;
        save(&format!("size-{pct:03}-thinking"), &make(1.0, 1.0, 1.0, 0.0, false, pulse, silent, pct, metrics))?;
        save(
            &format!("size-{pct:03}-slot-listening"),
            &with_slot(make(1.0, 1.0, 1.0, 0.0, false, live, wave, pct, metrics), SlotKind::Speech, partial_long),
        )?;
        save(
            &format!("size-{pct:03}-slot-reply"),
            &with_slot(make(1.0, 1.0, 1.0, 0.0, false, rest, silent, pct, metrics), SlotKind::Reply, reply_long),
        )?;
        save(
            &format!("size-{pct:03}-slot-hover-stop"),
            &with_slot(make(1.0, 1.0, 1.0, 1.0, false, live, wave, pct, metrics), SlotKind::Speech, partial_long),
        )?;
    }

    // Spring frames: real motion simulation at 240 Hz for deterministic open / close sequences.
    let (mut open_m, _) = simulate_motion(&[(0.0, true)]);
    let mut t = 0.0f32;
    let dt = 1.0 / 240.0;
    for target in [0.030f32, 0.060, 0.100, 0.200, 0.340] {
        while t < target - 1e-6 {
            open_m.step(true, false, dt);
            t += dt;
        }
        let frame = make(
            open_m.shape_open(),
            open_m.shape_alpha(),
            open_m.content_alpha(),
            0.0,
            false,
            live,
            wave,
            100,
            metrics,
        );
        save(&format!("open-{:03}", (target * 1000.0).round() as u32), &frame)?;
    }
    let (mut close_m, _) = simulate_motion(&[(1.5, true)]);
    let mut t = 0.0f32;
    for target in [0.035f32, 0.070, 0.120, 0.180, 0.240] {
        while t < target - 1e-6 {
            close_m.step(false, false, dt);
            t += dt;
        }
        let frame = make(
            close_m.shape_open(),
            close_m.shape_alpha(),
            close_m.content_alpha(),
            0.0,
            false,
            live,
            wave,
            100,
            metrics,
        );
        save(&format!("close-{:03}", (target * 1000.0).round() as u32), &frame)?;
    }
    // Rapid toggle: open 0.10 s → close 0.05 s → reopen 0.04 s → close 0.03 s → reopen 0.05 s.
    let (mut rapid, _) = simulate_motion(&[(0.10, true), (0.05, false), (0.04, true), (0.03, false)]);
    for _ in 0..12 {
        rapid.step(true, false, dt);
    }
    save(
        "rapid-toggle",
        &make(rapid.shape_open(), rapid.shape_alpha(), rapid.content_alpha(), 0.0, false, live, wave, 100, metrics),
    )?;
    let (rapid2, _) = simulate_motion(&[(0.10, true), (0.05, false)]);
    save(
        "rapid-toggle-closing",
        &make(rapid2.shape_open(), rapid2.shape_alpha(), rapid2.content_alpha(), 0.0, false, live, wave, 100, metrics),
    )?;

    // Reduce Motion: full-size shape cross-fading, no scaling.
    save("reduce-open-040", &make(1.0, 0.4, 0.4, 0.0, false, live, wave, 100, metrics))?;
    save("reduce-open-080", &make(1.0, 0.8, 0.8, 0.0, false, live, wave, 100, metrics))?;
    save("reduce-close-050", &make(1.0, 0.5, 0.5, 0.0, false, live, wave, 100, metrics))?;

    // Reply-then-hide: after the 3 s reply hold the notch fades its row out first (text fades
    // with it), then collapses back to the rest notch without any stale reply text.
    let (mut hide_m, _) = simulate_motion(&[(1.5, true)]);
    let mut ht = 0.0f32;
    for target in [0.035f32, 0.130] {
        while ht < target - 1e-6 {
            hide_m.step(false, false, dt);
            ht += dt;
        }
        let frame = with_slot(
            make(hide_m.shape_open(), hide_m.shape_alpha(), hide_m.content_alpha(), 0.0, false, rest, silent, 100, metrics),
            SlotKind::Reply,
            reply_short,
        );
        save(&format!("slot-reply-then-hide-{:03}", (target * 1000.0).round() as u32), &frame)?;
    }

    // Floating (notchless) restyle, with and without the text slot.
    save("floating-listening", &make(1.0, 1.0, 1.0, 0.0, false, live, wave, 100, floating))?;
    save("floating-thinking", &make(1.0, 1.0, 1.0, 0.0, false, pulse, silent, 100, floating))?;
    save("floating-hover-stop", &make(1.0, 1.0, 1.0, 1.0, false, live, wave, 100, floating))?;
    save("floating-open-050", &make(0.5, 1.0, 0.6, 0.0, false, live, wave, 100, floating))?;
    save(
        "floating-slot-listening",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, live, wave, 100, floating), SlotKind::Speech, partial_long),
    )?;
    save(
        "floating-slot-reply",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, rest, silent, 100, floating), SlotKind::Reply, reply_short),
    )?;
    save(
        "floating-slot-done",
        &with_slot(make(1.0, 1.0, 1.0, 0.0, false, rest, silent, 100, floating), SlotKind::Done, DONE_TEXT),
    )?;
    save(
        "floating-slot-hover-stop",
        &with_slot(make(1.0, 1.0, 1.0, 1.0, false, live, wave, 100, floating), SlotKind::Speech, partial_long),
    )?;
    Ok(())
}
