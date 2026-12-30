//! `watch_and_click` (control mode): keep clicking one control, in one place, while it stays
//! the same control — at local speed, with no model turn per click.
//!
//! The model names a control (visible label, or an element id from the latest snapshot). The
//! runner takes that control once from a fresh live tree and a cached screen frame (its role,
//! label, place, the text beside it, the window's text and a small look template), then before
//! every click re-reads the window tree and the screen stream frame and checks that everything
//! still matches: same role and label, moved at most [`POSITION_TOLERANCE_PX`], same nearby
//! text, mostly the same window text (digits ignored, so a counter or clock may tick), and the
//! same look. Any difference stops the loop and says what changed. It never follows a target
//! that moves.
//!
//! Safety: every click is inside the bound window and hits the verified control's current
//! rect; the window's own close/minimize/zoom corner is never clicked; clicks are at least one
//! [`MIN_CLICK_GAP_MS`] apart; consequential controls (or unlabeled button-like ones) go
//! through the existing approval label and confirm handler once before the first click; and
//! the loop stops on its limits, pause/cancel/new instruction, Esc, overlay Stop, user input
//! (desktop idle time, pointer movement), a new dialog/sheet, the window changing or going to
//! the background, or the control changing/disappearing.
//!
//! The semantics are re-implemented in Rust for Rashy's JSON tool format from ThinkFlowLab's
//! openSkydive `watch_click.py`, `same_control.py` and `appearance.py` (Apache-2.0).

use crate::locate::{match_snapshot, node_display_name_pub, normalize_label, WATCH_MIN_SCORE};
use crate::run_plan::{strip_invisible, tree_text};
use rashy_uia::{Rect, UiLayer, UiNode, UiSnapshot};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt;
use std::future::Future;

/// Default and hard-cap limits for one `watch_and_click` call.
pub const DEFAULT_MAX_SECONDS: f64 = 30.0;
pub const MAX_SECONDS: f64 = 120.0;
pub const DEFAULT_MAX_CLICKS: u32 = 600;
pub const MAX_CLICKS: u32 = 1000;

/// How far the control's center may drift between clicks and still count as the same place.
pub const POSITION_TOLERANCE_PX: i32 = 8;
/// How much the control's width/height may change.
pub const SIZE_TOLERANCE_PX: i32 = 8;
/// Minimum gap between the starts of two clicks.
pub const MIN_CLICK_GAP_MS: u64 = 60;
/// Input this close to one of our own clicks is still our own event (kept short so fast
/// clicking does not mask the user's input for the whole time between clicks).
pub const OWN_SLACK_MS: u64 = 15;
/// Input within this long after the approval is the answer's own (release of the click/key).
pub const GRACE_MS: u64 = 500;
/// Input this recent means the user is using the desktop.
pub const ACTIVE_WITHIN_MS: u64 = 3000;

/// Share of the window's text lines (digits aside) that must stay the same.
pub const WINDOW_SHARE: f32 = 0.7;
/// Pixels of padding around the control's box kept in its look template.
pub const LOOK_PAD: i32 = 4;
/// Pixels the look comparison may shift each way to absorb rendering jitter.
pub const LOOK_SHIFT_PX: i32 = 3;
/// Pixels per block in the look comparison (one colour average per block).
pub const BLOCK_PX: i32 = 4;
/// Largest mean colour difference (0-255) one block may show and still look the same.
const SHAPE_LIMIT: f32 = 12.0;
/// Largest mean colour difference (0-255) of the 4x4 tone grid and still look the same.
const TONE_LIMIT: f32 = 20.0;
/// A click itself makes most controls flash a pressed highlight or focus ring for a moment;
/// a changed look is only believed once it lasts this long after the last click.
pub const LOOK_SETTLE_MS: u64 = 450;

// ---- screen frame and look template -----------------------------------------------------------

/// A screen/window picture in RGB pixels, mapped back to screen points.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameImage {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub width_pts: i32,
    pub height_pts: i32,
    /// RGB, 3 bytes per pixel, row-major.
    pub rgb: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameGeometry {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub width_pts: i32,
    pub height_pts: i32,
}

impl FrameImage {
    pub fn from_bgra(bgra: &[u8], width: u32, height: u32, left: i32, top: i32, width_pts: i32, height_pts: i32) -> Option<Self> {
        let count = (width as usize).checked_mul(height as usize)?;
        if count == 0 || bgra.len() < count * 4 || width_pts <= 0 || height_pts <= 0 {
            return None;
        }
        let mut rgb = Vec::with_capacity(count * 3);
        for px in bgra.chunks_exact(4).take(count) {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        Some(Self { width, height, left, top, width_pts, height_pts, rgb })
    }

    pub fn geometry(&self) -> FrameGeometry {
        FrameGeometry {
            width: self.width,
            height: self.height,
            left: self.left,
            top: self.top,
            width_pts: self.width_pts,
            height_pts: self.height_pts,
        }
    }

    pub fn same_geometry(&self, geometry: &FrameGeometry) -> bool {
        self.width == geometry.width
            && self.height == geometry.height
            && self.left == geometry.left
            && self.top == geometry.top
            && self.width_pts == geometry.width_pts
            && self.height_pts == geometry.height_pts
    }

    pub fn pixel_at(&self, x: i32, y: i32) -> [u8; 3] {
        let cx = x.clamp(0, self.width as i32 - 1);
        let cy = y.clamp(0, self.height as i32 - 1);
        let i = ((cy as usize) * self.width as usize + cx as usize) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }

    /// Maps a screen-point rect to pixel coordinates (left, top, right, bottom), clamped to the frame.
    pub fn to_px(&self, rect: Rect) -> (i32, i32, i32, i32) {
        let sx = self.width as f64 / self.width_pts.max(1) as f64;
        let sy = self.height as f64 / self.height_pts.max(1) as f64;
        let map_x = |x: i32| (((x - self.left) as f64) * sx).round() as i32;
        let map_y = |y: i32| (((y - self.top) as f64) * sy).round() as i32;
        let l = map_x(rect.left).clamp(0, self.width as i32);
        let t = map_y(rect.top).clamp(0, self.height as i32);
        let r = map_x(rect.right).clamp(0, self.width as i32);
        let b = map_y(rect.bottom).clamp(0, self.height as i32);
        (l.min(r), t.min(b), l.max(r), t.max(b))
    }

    /// Average RGB of each `blocks` grid cell over `b` (left, top, right, bottom): 3 floats per block.
    fn block_colors(&self, b: (i32, i32, i32, i32), blocks: (usize, usize)) -> Vec<f32> {
        let w = (b.2 - b.0).max(1);
        let h = (b.3 - b.1).max(1);
        let (bw, bh) = (blocks.0.max(1), blocks.1.max(1));
        let mut out = vec![0f32; bw * bh * 3];
        for by in 0..bh {
            let y0 = b.1 + (by as i32) * h / bh as i32;
            let mut y1 = b.1 + ((by as i32 + 1) * h) / bh as i32;
            if y1 <= y0 {
                y1 = y0 + 1;
            }
            for bx in 0..bw {
                let x0 = b.0 + (bx as i32) * w / bw as i32;
                let mut x1 = b.0 + ((bx as i32 + 1) * w) / bw as i32;
                if x1 <= x0 {
                    x1 = x0 + 1;
                }
                let mut sum = [0f32; 3];
                let mut n = 0f32;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let p = self.pixel_at(x, y);
                        sum[0] += p[0] as f32;
                        sum[1] += p[1] as f32;
                        sum[2] += p[2] as f32;
                        n += 1.0;
                    }
                }
                let n = n.max(1.0);
                let idx = (by * bw + bx) * 3;
                out[idx] = sum[0] / n;
                out[idx + 1] = sum[1] / n;
                out[idx + 2] = sum[2] / n;
            }
        }
        out
    }
}

/// How a control looked when it was taken: coarse block colours (every [`BLOCK_PX`] px) of
/// its padded box plus a 4x4 tone grid of its box, so a pressed/selected look, a recoloured
/// button or a swapped icon differs while sub-pixel capture noise averages out.
#[derive(Debug, Clone, PartialEq)]
pub struct LookTemplate {
    frame: FrameGeometry,
    pad_px: i32,
    blocks: (usize, usize),
    block_colors: Vec<f32>,
    tone: Vec<f32>,
}

/// Result of comparing the fresh picture with the kept look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LookCheck {
    pub same: bool,
    /// Worst block colour difference (0-255) at the best small shift.
    pub shape: f32,
    /// Mean colour difference of the 4x4 tone grid at the best small shift.
    pub tone: f32,
    /// False when the picture no longer matches the reference geometry or the box is unusable.
    pub geometry_ok: bool,
}

fn padded_box(frame: &FrameImage, inner: (i32, i32, i32, i32), pad: i32) -> Option<(i32, i32, i32, i32)> {
    let max_x = frame.width as i32 - 1;
    let max_y = frame.height as i32 - 1;
    if inner.0 < 1 || inner.1 < 1 || inner.2 > max_x || inner.3 > max_y {
        return None;
    }
    let b = (
        (inner.0 - pad).max(1),
        (inner.1 - pad).max(1),
        (inner.2 + pad).min(max_x),
        (inner.3 + pad).min(max_y),
    );
    if b.2 - b.0 < 4 || b.3 - b.1 < 4 {
        return None;
    }
    Some(b)
}

/// Takes the look template of the control at `control_rect` from a reference frame.
pub fn build_look(frame: &FrameImage, control_rect: Rect) -> Result<LookTemplate, String> {
    let inner = frame.to_px(control_rect);
    let w = inner.2 - inner.0;
    let h = inner.3 - inner.1;
    if w < 4 || h < 4 {
        return Err("the control is too small in the screen picture to keep its look; nothing was clicked".into());
    }
    let Some(box_px) = padded_box(frame, inner, LOOK_PAD) else {
        return Err("the control is too near the window's edge to keep its look; nothing was clicked".into());
    };
    let box_w = (box_px.2 - box_px.0) as usize;
    let box_h = (box_px.3 - box_px.1) as usize;
    let blocks = (
        (box_w / BLOCK_PX as usize).max(1),
        (box_h / BLOCK_PX as usize).max(1),
    );
    Ok(LookTemplate {
        frame: frame.geometry(),
        pad_px: LOOK_PAD,
        blocks,
        block_colors: frame.block_colors(box_px, blocks),
        tone: frame.block_colors(inner, (4, 4)),
    })
}

/// Largest per-block mean colour difference (0-255) between two colour grids.
fn block_color_diff(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return f32::INFINITY;
    }
    let mut worst = 0f32;
    for (x, y) in a.chunks_exact(3).zip(b.chunks_exact(3)) {
        let d = ((x[0] - y[0]).abs() + (x[1] - y[1]).abs() + (x[2] - y[2]).abs()) / 3.0;
        worst = worst.max(d);
    }
    worst
}

/// Compares the control at `fresh_rect` in a fresh frame against its kept look template,
/// trying a small shift each way and keeping the smallest difference.
pub fn compare_look(template: &LookTemplate, frame: &FrameImage, fresh_rect: Rect) -> LookCheck {
    if !frame.same_geometry(&template.frame) {
        return LookCheck { same: false, shape: f32::INFINITY, tone: f32::INFINITY, geometry_ok: false };
    }
    let inner = frame.to_px(fresh_rect);
    let Some(padded) = padded_box(frame, inner, template.pad_px) else {
        return LookCheck { same: false, shape: f32::INFINITY, tone: f32::INFINITY, geometry_ok: true };
    };
    let max_x = frame.width as i32 - 1;
    let max_y = frame.height as i32 - 1;
    let mut best_ratio = f32::INFINITY;
    let mut best_shape = f32::INFINITY;
    let mut best_tone = f32::INFINITY;
    let mut any_pass = false;
    for dy in -LOOK_SHIFT_PX..=LOOK_SHIFT_PX {
        for dx in -LOOK_SHIFT_PX..=LOOK_SHIFT_PX {
            let b = (padded.0 + dx, padded.1 + dy, padded.2 + dx, padded.3 + dy);
            if b.0 < 1 || b.1 < 1 || b.2 > max_x || b.3 > max_y {
                continue;
            }
            let cur_blocks = frame.block_colors(b, template.blocks);
            let shape = block_color_diff(&template.block_colors, &cur_blocks);
            let cur_tone = frame.block_colors((inner.0 + dx, inner.1 + dy, inner.2 + dx, inner.3 + dy), (4, 4));
            let tone = block_color_diff(&template.tone, &cur_tone);
            let ratio = (shape / SHAPE_LIMIT).max(tone / TONE_LIMIT);
            if ratio < best_ratio {
                best_ratio = ratio;
                best_shape = shape;
                best_tone = tone;
            }
            if shape <= SHAPE_LIMIT && tone <= TONE_LIMIT {
                any_pass = true;
            }
        }
    }
    LookCheck { same: any_pass, shape: best_shape, tone: best_tone, geometry_ok: true }
}

// ---- text checks ------------------------------------------------------------------------------

/// A line with its numbers left out: what stays the same while a clock ticks or a counter counts.
pub fn kind_line(text: &str) -> Option<String> {
    let clean = strip_invisible(text).to_ascii_lowercase();
    let collapsed = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(collapsed.len());
    let mut in_digits = false;
    for c in collapsed.chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                out.push('#');
                in_digits = true;
            }
        } else {
            out.push(c);
            in_digits = false;
        }
    }
    Some(out)
}

fn window_lines(snap: &UiSnapshot) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for n in &snap.nodes {
        if let Some(l) = kind_line(&n.name) {
            set.insert(l);
        }
        if let Some(l) = n.value.as_deref().and_then(kind_line) {
            set.insert(l);
        }
        if let Some(l) = n.state.as_deref().and_then(kind_line) {
            set.insert(l);
        }
    }
    if let Some(l) = kind_line(&snap.window.title) {
        set.insert(l);
    }
    set
}

/// Labels of the controls sharing the target's row (overlapping its height), digits aside.
fn row_lines(snap: &UiSnapshot, index: usize) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let Some(ctrl) = snap.nodes.get(index) else {
        return set;
    };
    let area = ctrl.rect.area().max(1);
    if let Some(l) = kind_line(&node_display_name_pub(ctrl)) {
        set.insert(l);
    }
    for (i, n) in snap.nodes.iter().enumerate() {
        if i == index {
            continue;
        }
        let r = n.rect;
        if r.is_empty() || r.area() > area.saturating_mul(16) {
            continue;
        }
        if r.top < ctrl.rect.bottom && r.bottom > ctrl.rect.top {
            if let Some(l) = kind_line(&n.name) {
                set.insert(l);
            }
        }
    }
    set
}

fn is_dialog_node(n: &UiNode) -> bool {
    matches!(n.layer, Some(UiLayer::Dialog) | Some(UiLayer::Sheet))
        || matches!(n.role.trim().to_ascii_lowercase().as_str(), "dialog" | "sheet" | "alert")
}

fn dialog_key(n: &UiNode) -> String {
    format!(
        "{}:{}",
        n.role.trim().to_ascii_lowercase(),
        kind_line(&node_display_name_pub(n)).unwrap_or_default()
    )
}

fn dialog_keys(snap: &UiSnapshot) -> BTreeSet<String> {
    snap.nodes.iter().filter(|n| is_dialog_node(n)).map(dialog_key).collect()
}

fn new_dialog(kept: &BTreeSet<String>, fresh: &UiSnapshot) -> Option<String> {
    fresh
        .nodes
        .iter()
        .filter(|n| is_dialog_node(n) && !kept.contains(&dialog_key(n)))
        .map(|n| format!("{} \"{}\"", n.role.trim(), node_display_name_pub(n)))
        .next()
        .map(|d| format!("a dialog or sheet appeared: {d}"))
}

fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f32 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let inter = a.intersection(b).count() as f32;
    let union = a.union(b).count() as f32;
    if union == 0.0 {
        1.0
    } else {
        inter / union
    }
}

/// Whether the tree text shows `cond` (case-insensitive, bidi marks aside). A numeric condition
/// matches only a whole number, so `"0"` does not match `"10"` or `"0.5"`.
pub fn tree_has_condition(tree: &str, cond: &str) -> bool {
    let hay = strip_invisible(tree).to_ascii_lowercase();
    let needle = strip_invisible(cond).trim().to_ascii_lowercase();
    if needle.is_empty() {
        return false;
    }
    let starts_num = needle.chars().next().is_some_and(|c| c.is_ascii_digit());
    let ends_num = needle.chars().last().is_some_and(|c| c.is_ascii_digit());
    let boundary = |c: char| c.is_alphanumeric() || c == '.' || c == ',';
    let mut from = 0usize;
    while let Some(pos) = hay[from..].find(&needle) {
        let abs = from + pos;
        let end = abs + needle.len();
        let before_ok = !starts_num || hay[..abs].chars().next_back().map_or(true, |c| !boundary(c));
        let after_ok = !ends_num || hay[end..].chars().next().map_or(true, |c| !boundary(c));
        if before_ok && after_ok {
            return true;
        }
        let step = hay[abs..].chars().next().map_or(1, |c| c.len_utf8());
        from = abs + step;
    }
    false
}

// ---- arguments --------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct WatchArgs {
    pub app: Option<String>,
    pub name: String,
    pub id: Option<String>,
    pub max_seconds: f64,
    pub max_clicks: u32,
    /// Optional `tree_text` condition that ends the clicking (e.g. a counter showing "0").
    pub down: Option<String>,
    /// Notes about limits that were clamped to the hard caps.
    pub clamped: Vec<String>,
    pub given_max_seconds: bool,
    pub given_max_clicks: bool,
}

/// Parses and validates `watch_and_click` arguments, clamping limits to the hard caps.
pub fn parse_watch_args(args: &Value) -> Result<WatchArgs, String> {
    let obj = args
        .as_object()
        .ok_or("watch_and_click arguments must be a JSON object")?;
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if name.is_empty() && id.is_none() {
        return Err(
            "watch_and_click needs `name` (the visible label of the control, e.g. \"Next\" or \"+\") or `id` from the latest snapshot"
                .into(),
        );
    }
    let app = obj
        .get("app")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut clamped = Vec::new();
    let mut given_max_seconds = false;
    let max_seconds = match obj.get("max_seconds") {
        None | Some(Value::Null) => DEFAULT_MAX_SECONDS,
        Some(v) => {
            let secs = v
                .as_f64()
                .ok_or("`max_seconds` must be a positive number")?;
            if !secs.is_finite() || secs <= 0.0 {
                return Err("`max_seconds` must be a positive number".into());
            }
            given_max_seconds = true;
            if secs > MAX_SECONDS {
                clamped.push(format!("max_seconds {secs} was clamped to the maximum {MAX_SECONDS}"));
                MAX_SECONDS
            } else {
                secs
            }
        }
    };
    let mut given_max_clicks = false;
    let max_clicks = match obj.get("max_clicks") {
        None | Some(Value::Null) => DEFAULT_MAX_CLICKS,
        Some(v) => {
            let n = match v.as_u64() {
                Some(n) => n,
                None => {
                    let f = v
                        .as_f64()
                        .ok_or("`max_clicks` must be a whole number from 1")?;
                    if !f.is_finite() || f < 1.0 || f.fract() != 0.0 {
                        return Err("`max_clicks` must be a whole number from 1".into());
                    }
                    f as u64
                }
            };
            if n < 1 {
                return Err("`max_clicks` must be a whole number from 1".into());
            }
            given_max_clicks = true;
            if n > MAX_CLICKS as u64 {
                clamped.push(format!("max_clicks {n} was clamped to the maximum {MAX_CLICKS}"));
                MAX_CLICKS
            } else {
                n as u32
            }
        }
    };
    let down = match obj.get("down") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        }
        Some(Value::Object(d)) => {
            let t = d
                .get("tree_text")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if t.is_empty() {
                return Err(
                    "`down` needs {\"tree_text\":\"...\"} (the text the tree shows when the clicking should end, e.g. \"0\")"
                        .into(),
                );
            }
            Some(t.to_string())
        }
        Some(_) => return Err("`down` must be {\"tree_text\":\"...\"} or a string".into()),
    };
    Ok(WatchArgs {
        app,
        name,
        id,
        max_seconds,
        max_clicks,
        down,
        clamped,
        given_max_seconds,
        given_max_clicks,
    })
}

// ---- control state and verification -----------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct WindowSignature {
    hwnd: isize,
    title: String,
    title_kind: String,
    process: String,
    process_name: String,
    width: i32,
    height: i32,
}

impl WindowSignature {
    fn from(snap: &UiSnapshot) -> Self {
        Self {
            hwnd: snap.window.hwnd,
            title: snap.window.title.clone(),
            title_kind: kind_line(&snap.window.title).unwrap_or_default(),
            process: snap.window.process_name.trim().to_ascii_lowercase(),
            process_name: snap.window.process_name.clone(),
            width: snap.window.rect.width(),
            height: snap.window.rect.height(),
        }
    }
}

/// Identity and context of the control taken at the start of the watch.
#[derive(Debug, Clone)]
pub struct ControlState {
    pub element_id: String,
    pub role: String,
    pub name: String,
    pub norm_name: String,
    automation_id: String,
    pub rect: Rect,
    pub center: (i32, i32),
    row: BTreeSet<String>,
    window_lines: BTreeSet<String>,
    dialogs: BTreeSet<String>,
    look: LookTemplate,
    window: WindowSignature,
}

/// What was verified about the control on one fresh read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedControl {
    pub index: usize,
    pub id: String,
    pub role: String,
    pub raw_name: String,
    pub rect: Rect,
    pub center: (i32, i32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControlChange {
    Missing { role: String, name: String },
    Renamed { role: String, from: String, to: String },
    RoleChanged { from: String, to: String },
    Disabled { role: String, name: String },
    Protected { role: String, name: String },
    Moved { px: i32, from: (i32, i32), to: (i32, i32) },
    Resized { from: (i32, i32), to: (i32, i32) },
    RowChanged,
    WindowText { share: f32 },
    Look { shape: f32, tone: f32 },
}

impl ControlChange {
    pub fn stop_kind(&self) -> StopKind {
        match self {
            Self::Missing { .. } => StopKind::TargetMissing,
            Self::Disabled { .. } => StopKind::TargetDisabled,
            _ => StopKind::TargetChanged,
        }
    }

    pub fn describe(&self, kept_name: &str, role: &str) -> String {
        match self {
            Self::Missing { role, name } => format!("the target {role} \"{name}\" is no longer in the window tree"),
            Self::Renamed { role, from, to } => format!("{role} changed from \"{from}\" to \"{to}\""),
            Self::RoleChanged { from, to } => format!("the {role} \"{kept_name}\" changed role from {from} to {to}"),
            Self::Disabled { role, name } => format!("the target {role} \"{name}\" became disabled"),
            Self::Protected { role, name } => format!("the target {role} \"{name}\" became a protected field"),
            Self::Moved { px, from, to } => format!(
                "it moved {px} px (from ({},{}) to ({},{}))",
                from.0, from.1, to.0, to.1
            ),
            Self::Resized { from, to } => format!("its size changed from {}x{} to {}x{}", from.0, from.1, to.0, to.1),
            Self::RowChanged => "the text beside it changed (another row or item)".into(),
            Self::WindowText { share } => format!(
                "most of the window's text changed (another page or dialog; {:.0}% shared)",
                share * 100.0
            ),
            Self::Look { shape, tone } => format!(
                "it no longer looks the same (blocks {shape:.0}/{SHAPE_LIMIT:.0}, tone {tone:.0}/{TONE_LIMIT:.0}; pressed, selected or another control)"
            ),
        }
    }
}

/// Names the control in approval messages and gate calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlAsk {
    pub element_id: String,
    pub name: String,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalAsk {
    pub label: String,
    pub name: String,
    pub role: String,
    pub max_clicks: u32,
    pub max_seconds: f64,
}

/// The control's center, refused unless the whole control rect sits inside the window rect.
pub fn click_point_in_window(window: Rect, control: Rect) -> Result<(i32, i32), String> {
    if window.is_empty() {
        return Err("the bound window has no on-screen bounds; nothing was clicked".into());
    }
    if control.is_empty() {
        return Err("the control has no on-screen area; nothing was clicked".into());
    }
    let inside = control.left >= window.left
        && control.top >= window.top
        && control.right <= window.right
        && control.bottom <= window.bottom;
    let center = control.center();
    if !inside || !window.contains_point(center.0, center.1) {
        return Err(format!(
            "control rect [{}..{}, {}..{}] is outside the bound window [{}..{}, {}..{}]; nothing was clicked",
            control.left, control.right, control.top, control.bottom,
            window.left, window.right, window.top, window.bottom
        ));
    }
    Ok(center)
}

/// The window's own close/minimize/zoom corner (macOS: top left; elsewhere: top right).
pub fn window_button_corner(window: Rect) -> Rect {
    #[cfg(target_os = "macos")]
    {
        Rect {
            left: window.left,
            top: window.top,
            right: window.left + 84,
            bottom: window.top + 44,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        Rect {
            left: window.right - 140,
            top: window.top,
            right: window.right,
            bottom: window.top + 32,
        }
    }
}

fn validate_control_node(node: &UiNode) -> Result<(), String> {
    let label = node_display_name_pub(node);
    if node.is_protected {
        return Err(format!("target \"{label}\" is a protected password field; nothing was clicked"));
    }
    if !node.is_enabled {
        return Err(format!("target \"{label}\" is disabled; nothing was clicked"));
    }
    if node.rect.is_empty() {
        return Err(format!("target \"{label}\" has no on-screen area; nothing was clicked"));
    }
    Ok(())
}

/// Resolves the target control from the initial snapshot: by id, exact label, then the tree
/// matcher (`locate`'s ranking: role words stripped, contains, word overlap, ordinal).
pub fn resolve_initial_control(name: &str, id: Option<&str>, snap: &UiSnapshot) -> Result<usize, String> {
    let want = normalize_label(name);
    if let Some(id) = id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(idx) = snap.nodes.iter().position(|n| n.id.eq_ignore_ascii_case(id)) {
            let node = &snap.nodes[idx];
            let node_norm = normalize_label(&node_display_name_pub(node));
            if !want.is_empty() && node_norm != want && !node_norm.contains(&want) {
                return Err(format!(
                    "element {id} is \"{}\" in the current tree, not \"{}\"; nothing was clicked",
                    node_display_name_pub(node),
                    name.trim()
                ));
            }
            validate_control_node(node)?;
            return Ok(idx);
        }
        if want.is_empty() {
            return Err(format!("element id {id} is not in the current window tree; nothing was clicked"));
        }
        // Stale id: fall back to the label.
    }
    if want.is_empty() {
        return Err("watch_and_click needs `name` (visible label of the control) or `id`".into());
    }
    let exact: Vec<usize> = snap
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| normalize_label(&node_display_name_pub(n)) == want)
        .map(|(i, _)| i)
        .collect();
    if exact.len() == 1 {
        validate_control_node(&snap.nodes[exact[0]])?;
        return Ok(exact[0]);
    }
    if exact.len() > 1 {
        let usable: Vec<usize> = exact
            .iter()
            .copied()
            .filter(|&i| snap.nodes[i].is_enabled && snap.nodes[i].is_interactive() && !snap.nodes[i].rect.is_empty())
            .collect();
        if usable.len() == 1 {
            validate_control_node(&snap.nodes[usable[0]])?;
            return Ok(usable[0]);
        }
        let ids: Vec<String> = exact
            .iter()
            .take(6)
            .map(|&i| format!("{} \"{}\"", snap.nodes[i].id, snap.nodes[i].role))
            .collect();
        return Err(format!(
            "ambiguous: {} controls are named \"{}\" in the current tree ({}) — pass `id` from the latest snapshot or a more specific name; nothing was clicked",
            exact.len(),
            name.trim(),
            ids.join(", ")
        ));
    }
    let report = match_snapshot(snap, name);
    let Some(best) = report.hits.first() else {
        return Err(format!(
            "no control named \"{}\" is in the current window tree; nothing was clicked",
            name.trim()
        ));
    };
    let tied_usable = report
        .hits
        .iter()
        .filter(|h| (h.score - best.score).abs() < 0.01 && h.enabled && h.interactive)
        .count();
    if report.ambiguous || best.score < WATCH_MIN_SCORE || tied_usable > 1 {
        let candidates: Vec<String> = report
            .hits
            .iter()
            .take(4)
            .map(|h| format!("{} (\\\"{}\\\" score {:.0})", h.id, h.name, h.score))
            .collect();
        let suffix = if candidates.is_empty() {
            String::new()
        } else {
            format!("; closest: {}", candidates.join(", "))
        };
        return Err(format!(
            "no control clearly matches \"{}\" in the current window tree{suffix}; pass the exact visible label or the id from the latest snapshot; nothing was clicked",
            name.trim()
        ));
    }
    let Some(idx) = snap.nodes.iter().position(|n| n.id == best.id) else {
        return Err(format!("element {} vanished from the tree; nothing was clicked", best.id));
    };
    validate_control_node(&snap.nodes[idx])?;
    Ok(idx)
}

fn take_control(snap: &UiSnapshot, index: usize, frame: &FrameImage) -> Result<ControlState, String> {
    let node = snap
        .nodes
        .get(index)
        .ok_or("the target control is not in the window tree; nothing was clicked")?;
    validate_control_node(node)?;
    let window_rect = snap.window.rect;
    click_point_in_window(window_rect, node.rect)?;
    let corner = window_button_corner(window_rect);
    if node.rect.intersects(&corner) {
        return Err(format!(
            "the target \"{}\" is at the window's own close, minimize or zoom buttons; nothing was clicked",
            node_display_name_pub(node)
        ));
    }
    let look = build_look(frame, node.rect)?;
    let label = node_display_name_pub(node);
    Ok(ControlState {
        element_id: node.id.clone(),
        role: node.role.trim().to_ascii_lowercase(),
        name: label.clone(),
        norm_name: normalize_label(&label),
        automation_id: node.automation_id.trim().to_ascii_lowercase(),
        rect: node.rect,
        center: node.center(),
        row: row_lines(snap, index),
        window_lines: window_lines(snap),
        dialogs: dialog_keys(snap),
        look,
        window: WindowSignature::from(snap),
    })
}

fn window_changed(kept: &WindowSignature, fresh: &UiSnapshot, bound_hwnd: isize) -> Option<String> {
    if fresh.window.hwnd != bound_hwnd {
        return Some(format!("the bound window changed (now window {})", fresh.window.hwnd));
    }
    if fresh.window.is_minimized {
        return Some("the bound window was minimized".into());
    }
    let process = fresh.window.process_name.trim().to_ascii_lowercase();
    if !kept.process.is_empty() && process != kept.process {
        return Some(format!(
            "the bound window's app changed from \"{}\" to \"{}\"",
            kept.process_name, fresh.window.process_name
        ));
    }
    let title_kind = kind_line(&fresh.window.title).unwrap_or_default();
    if title_kind != kept.title_kind {
        return Some(format!(
            "the window title changed from \"{}\" to \"{}\"",
            kept.title, fresh.window.title
        ));
    }
    let r = fresh.window.rect;
    if r.is_empty() {
        return Some("the bound window has no on-screen bounds any more".into());
    }
    if (r.width() - kept.width).abs() > 2 || (r.height() - kept.height).abs() > 2 {
        return Some(format!(
            "the window changed size from {}x{} to {}x{}",
            kept.width,
            kept.height,
            r.width(),
            r.height()
        ));
    }
    None
}

/// Checks the control in `fresh` against the kept state. Returns the verified fresh node or
/// exactly what changed.
pub fn verify_control(kept: &ControlState, fresh: &UiSnapshot) -> Result<VerifiedControl, ControlChange> {
    let norm_role = |n: &UiNode| n.role.trim().to_ascii_lowercase();
    let same_full = |n: &UiNode| {
        norm_role(n) == kept.role
            && normalize_label(&node_display_name_pub(n)) == kept.norm_name
            && (kept.automation_id.is_empty()
                || n.automation_id.trim().eq_ignore_ascii_case(&kept.automation_id))
    };
    let mut candidates: Vec<(usize, i64)> = fresh
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| same_full(n))
        .map(|(i, n)| {
            let c = n.center();
            let dx = (c.0 - kept.center.0) as i64;
            let dy = (c.1 - kept.center.1) as i64;
            (i, dx * dx + dy * dy)
        })
        .collect();
    candidates.sort_by_key(|(_, d)| *d);
    let Some(&(index, _)) = candidates.first() else {
        // Look near the old place for a rename or role change.
        let near = fresh
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                if n.rect.is_empty() {
                    return false;
                }
                let c = n.center();
                let dx = c.0 - kept.center.0;
                let dy = c.1 - kept.center.1;
                dx * dx + dy * dy <= 32 * 32
            })
            .min_by_key(|(_, n)| {
                let c = n.center();
                let dx = (c.0 - kept.center.0) as i64;
                let dy = (c.1 - kept.center.1) as i64;
                dx * dx + dy * dy
            });
        if let Some((_, n)) = near {
            let label = node_display_name_pub(n);
            if normalize_label(&label) != kept.norm_name {
                return Err(ControlChange::Renamed {
                    role: kept.role.clone(),
                    from: kept.name.clone(),
                    to: label,
                });
            }
            if norm_role(n) != kept.role {
                return Err(ControlChange::RoleChanged {
                    from: kept.role.clone(),
                    to: norm_role(n),
                });
            }
        }
        return Err(ControlChange::Missing {
            role: kept.role.clone(),
            name: kept.name.clone(),
        });
    };
    let node = &fresh.nodes[index];
    if !node.is_enabled {
        return Err(ControlChange::Disabled {
            role: kept.role.clone(),
            name: kept.name.clone(),
        });
    }
    if node.is_protected {
        return Err(ControlChange::Protected {
            role: kept.role.clone(),
            name: kept.name.clone(),
        });
    }
    let center = node.center();
    let dx = (center.0 - kept.center.0) as f64;
    let dy = (center.1 - kept.center.1) as f64;
    let dist = (dx * dx + dy * dy).sqrt().round() as i32;
    if dist > POSITION_TOLERANCE_PX {
        return Err(ControlChange::Moved {
            px: dist,
            from: kept.center,
            to: center,
        });
    }
    let (w, h) = (node.rect.width(), node.rect.height());
    if (w - kept.rect.width()).abs() > SIZE_TOLERANCE_PX || (h - kept.rect.height()).abs() > SIZE_TOLERANCE_PX {
        return Err(ControlChange::Resized {
            from: (kept.rect.width(), kept.rect.height()),
            to: (w, h),
        });
    }
    if row_lines(fresh, index) != kept.row {
        return Err(ControlChange::RowChanged);
    }
    let share = jaccard(&kept.window_lines, &window_lines(fresh));
    if share < WINDOW_SHARE {
        return Err(ControlChange::WindowText { share });
    }
    Ok(VerifiedControl {
        index,
        id: node.id.clone(),
        role: norm_role(node),
        raw_name: node_display_name_pub(node),
        rect: node.rect,
        center,
    })
}

// ---- driver trait and report ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interrupt {
    Cancelled,
    Paused,
    Steered,
}

/// Seconds since the user's last key event, scroll-wheel turn, or right/other mouse button.
/// The watcher's own actions are pointer moves and left clicks, so these are always the user's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UserOnlyInput {
    pub key_seconds: f64,
    pub scroll_seconds: f64,
    pub other_button_seconds: f64,
}

#[derive(Debug, Clone)]
pub struct ClickRequest {
    pub element_id: String,
    pub name: String,
    pub role: String,
    pub rect: Rect,
    pub center: (i32, i32),
    /// 1-based click number in this watch.
    pub click_index: usize,
    pub snap: UiSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClickOutcome {
    pub aborted_by_user: bool,
    pub summary: String,
    pub duration_ms: u64,
}

/// Host operations the watch loop needs; implemented by the harness and by test fakes.
pub trait WatchDriver {
    fn now_ms(&mut self) -> u64;
    fn sleep_ms(&mut self, ms: u64) -> impl Future<Output = bool> + Send;
    fn initial_snapshot(&mut self, app: Option<&str>) -> impl Future<Output = Result<UiSnapshot, String>> + Send;
    fn fresh_snapshot(&mut self, hwnd: isize) -> impl Future<Output = Option<UiSnapshot>> + Send;
    fn capture_frame(&mut self, hwnd: isize, window_rect: Rect) -> Option<FrameImage>;
    fn foreground_hwnd(&mut self) -> Option<isize>;
    fn pointer_pos(&mut self) -> Option<(i32, i32)>;
    fn desktop_idle_seconds(&mut self) -> Option<f64>;
    fn user_only_input(&mut self) -> Option<UserOnlyInput> {
        None
    }
    fn left_button_down(&mut self) -> Option<bool> {
        None
    }
    fn escape_down(&mut self) -> bool;
    fn interruption(&mut self) -> Option<Interrupt>;
    fn approval_label(&self, control: &ControlAsk, snap: &UiSnapshot) -> Option<String>;
    fn approve(
        &mut self,
        ask: ApprovalAsk,
        control: &ControlAsk,
        snap: &UiSnapshot,
    ) -> impl Future<Output = bool> + Send;
    fn execute_click(&mut self, click: ClickRequest) -> impl Future<Output = Result<ClickOutcome, String>> + Send;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopKind {
    LimitClicks,
    LimitSeconds,
    ConditionMet,
    ConditionAlreadyMet,
    Refused,
    NotRun,
    Invalid,
    TargetChanged,
    TargetMissing,
    TargetDisabled,
    Dialog,
    WindowChanged,
    WindowBackground,
    WindowGone,
    UserInput,
    Escape,
    Stopped,
    Paused,
    Steered,
    NoPicture,
    ClickFailed,
}

impl StopKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::LimitClicks => "limit_clicks",
            Self::LimitSeconds => "limit_seconds",
            Self::ConditionMet => "condition_met",
            Self::ConditionAlreadyMet => "condition_already_met",
            Self::Refused => "refused",
            Self::NotRun => "not_run",
            Self::Invalid => "invalid",
            Self::TargetChanged => "changed",
            Self::TargetMissing => "missing",
            Self::TargetDisabled => "disabled",
            Self::Dialog => "dialog",
            Self::WindowChanged => "window_changed",
            Self::WindowBackground => "window_background",
            Self::WindowGone => "window_gone",
            Self::UserInput => "user_input",
            Self::Escape => "escape",
            Self::Stopped => "stopped",
            Self::Paused => "paused",
            Self::Steered => "steered",
            Self::NoPicture => "no_picture",
            Self::ClickFailed => "click_failed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::LimitClicks => "the click limit was reached",
            Self::LimitSeconds => "the time limit was reached",
            Self::ConditionMet => "the target condition was met",
            Self::ConditionAlreadyMet => "the target condition was already met",
            Self::Refused => "not approved",
            Self::NotRun => "not run",
            Self::Invalid => "invalid arguments",
            Self::TargetChanged => "the control changed or moved",
            Self::TargetMissing => "the target is no longer in the window tree",
            Self::TargetDisabled => "the target became disabled",
            Self::Dialog => "a dialog or sheet appeared",
            Self::WindowChanged => "the window changed",
            Self::WindowBackground => "the window is not in the foreground",
            Self::WindowGone => "the window could not be read",
            Self::UserInput => "you used the mouse or keyboard",
            Self::Escape => "Esc was pressed",
            Self::Stopped => "Cancelled by user",
            Self::Paused => "the run was paused",
            Self::Steered => "the user changed the instruction",
            Self::NoPicture => "no usable screen picture",
            Self::ClickFailed => "a click failed",
        }
    }

    pub fn is_success(self) -> bool {
        matches!(self, Self::LimitClicks | Self::LimitSeconds | Self::ConditionMet)
    }
}

#[derive(Debug, Clone)]
pub struct ControlSummary {
    pub name: String,
    pub role: String,
    pub window_title: String,
    pub rect: Rect,
    pub center: (i32, i32),
}

#[derive(Debug, Clone)]
pub struct WatchReport {
    pub name: String,
    pub role: String,
    pub window_title: String,
    pub app: Option<String>,
    pub clicks: usize,
    pub max_clicks: u32,
    pub max_seconds: f64,
    pub duration_ms: u64,
    pub stop: StopKind,
    pub detail: String,
    pub target: Option<ControlSummary>,
    pub fresh: Option<UiSnapshot>,
    pub clamped: Vec<String>,
    pub given_max_clicks: bool,
    pub given_max_seconds: bool,
    pub user_input_watch: bool,
    pub look_checked: bool,
}

fn fmt_secs(secs: f64) -> String {
    if (secs - secs.round()).abs() < 0.05 {
        format!("{:.0}", secs.round())
    } else {
        format!("{secs:.1}")
    }
}

impl WatchReport {
    /// The report handed back to the model.
    pub fn to_model_text(&self) -> String {
        let target = if self.name.trim().is_empty() {
            "the control".to_string()
        } else {
            format!("\"{}\"", self.name)
        };
        let mut out = String::new();
        let not_run = self.clicks == 0
            && matches!(
                self.stop,
                StopKind::NotRun
                    | StopKind::Invalid
                    | StopKind::Refused
                    | StopKind::ConditionAlreadyMet
                    | StopKind::NoPicture
                    | StopKind::WindowGone
                    | StopKind::WindowChanged
                    | StopKind::WindowBackground
                    | StopKind::Dialog
                    | StopKind::TargetMissing
                    | StopKind::TargetDisabled
                    | StopKind::TargetChanged
            );
        if not_run {
            out.push_str(&format!(
                "watch_and_click NOT RUN: {}. Nothing was clicked.",
                self.detail.trim().trim_end_matches('.').to_string()
            ));
        } else if self.clicks == 0 {
            let mut why = self.stop.label().to_string();
            if !self.detail.trim().is_empty() {
                why.push_str(": ");
                why.push_str(self.detail.trim());
            }
            out.push_str(&format!("watch_and_click: 0 clicks; stopped: {why}."));
        } else {
            let secs = self.duration_ms as f64 / 1000.0;
            let mut why = self.stop.label().to_string();
            if !self.detail.trim().is_empty() {
                why.push_str(": ");
                why.push_str(self.detail.trim());
            }
            let times = if self.clicks == 1 {
                "1 time".to_string()
            } else {
                format!("{} times", self.clicks)
            };
            out.push_str(&format!(
                "watch_and_click: clicked {} {} in {:.1} s; stopped: {why}.",
                target, times, secs
            ));
        }
        if let Some(target) = &self.target {
            out.push_str(&format!(
                " Target: {} \"{}\" at ({},{}) in \"{}\".",
                target.role, target.name, target.center.0, target.center.1, target.window_title
            ));
        } else if !self.window_title.trim().is_empty() && !self.name.trim().is_empty() {
            out.push_str(&format!(" Window: \"{}\".", self.window_title));
        }
        if !self.clamped.is_empty() {
            out.push_str(&format!(" Note: {}.", self.clamped.join("; ")));
        }
        if !self.user_input_watch {
            out.push_str(" Note: desktop idle time could not be read on this system, so stopping on mouse/keyboard use is limited to Esc, pointer movement and Stop/pause.");
        }
        if self.fresh.is_some() {
            out.push_str(" Fresh app state follows; inspect it before the next step.");
        } else {
            out.push_str(" No fresh window tree is attached; inspect the screen before the next step.");
        }
        out
    }
}

fn interrupt_stop(interrupt: Interrupt) -> (StopKind, String) {
    match interrupt {
        Interrupt::Cancelled => (StopKind::Stopped, "Cancelled by user".into()),
        Interrupt::Paused => (StopKind::Paused, "paused by the user".into()),
        Interrupt::Steered => (StopKind::Steered, "the user changed the instruction".into()),
    }
}

fn user_active(
    driver: &mut impl WatchDriver,
    now_ms: u64,
    grace_until_ms: u64,
    own_spans: &[(u64, u64)],
) -> Option<String> {
    let kinds = driver.user_only_input();
    let overall = if kinds.is_none() { driver.desktop_idle_seconds() } else { None };
    if kinds.is_none() && overall.is_none() {
        return None;
    }
    if now_ms > grace_until_ms && driver.left_button_down() == Some(true) {
        return Some("the left mouse button is held down".into());
    }
    // On macOS the overall idle reading can place our own synthetic left clicks a few hundred ms
    // before they happened; where each kind is readable, keys, the wheel and other buttons (which
    // our clicks never produce) are checked instead.
    if let Some(kinds) = kinds {
        let checked = |secs: f64| -> Option<f64> {
            if !secs.is_finite() || secs < 0.0 {
                return None;
            }
            let last_input_ms = now_ms as f64 - secs * 1000.0;
            (last_input_ms > grace_until_ms as f64).then_some(secs)
        };
        if let Some(secs) = checked(kinds.key_seconds) {
            return Some(format!("a key was pressed {secs:.1} s before the check"));
        }
        if let Some(secs) = checked(kinds.scroll_seconds) {
            return Some(format!("the scroll wheel was turned {secs:.1} s before the check"));
        }
        if let Some(secs) = checked(kinds.other_button_seconds) {
            return Some(format!("the right or another mouse button was pressed {secs:.1} s before the check"));
        }
        return None;
    }
    let idle = overall?;
    if !idle.is_finite() || idle < 0.0 {
        return None;
    }
    if idle * 1000.0 >= ACTIVE_WITHIN_MS as f64 {
        return None;
    }
    let last_input_ms = now_ms as f64 - idle * 1000.0;
    if last_input_ms <= grace_until_ms as f64 {
        return None;
    }
    for (start, end) in own_spans {
        if last_input_ms >= *start as f64 - OWN_SLACK_MS as f64
            && last_input_ms <= *end as f64 + OWN_SLACK_MS as f64
        {
            return None;
        }
    }
    Some(format!("last input {idle:.1} s before the check"))
}

fn elapsed_secs(now_ms: u64, started_ms: u64) -> f64 {
    now_ms.saturating_sub(started_ms) as f64 / 1000.0
}

#[allow(clippy::too_many_arguments)]
fn pre_click_stop(
    driver: &mut impl WatchDriver,
    args: &WatchArgs,
    started_ms: u64,
    clicks: usize,
    grace_until_ms: u64,
    own_spans: &[(u64, u64)],
) -> Option<(StopKind, String)> {
    if clicks >= args.max_clicks as usize {
        let suffix = if args.given_max_clicks { " you gave" } else { "" };
        return Some((StopKind::LimitClicks, format!("(max_clicks={}{suffix})", args.max_clicks)));
    }
    let now = driver.now_ms();
    if elapsed_secs(now, started_ms) >= args.max_seconds {
        let suffix = if args.given_max_seconds { " you gave" } else { "" };
        return Some((
            StopKind::LimitSeconds,
            format!("(max_seconds={}{suffix})", fmt_secs(args.max_seconds)),
        ));
    }
    if let Some(interrupt) = driver.interruption() {
        return Some(interrupt_stop(interrupt));
    }
    if driver.escape_down() {
        return Some((StopKind::Escape, "Esc was pressed".into()));
    }
    if let Some(why) = user_active(driver, now, grace_until_ms, own_spans) {
        return Some((StopKind::UserInput, why));
    }
    None
}

/// Runs one `watch_and_click` control-mode call against `driver`.
pub async fn run_watch_click(args: &WatchArgs, driver: &mut impl WatchDriver) -> WatchReport {
    let started_ms = driver.now_ms();
    let mut report = WatchReport {
        name: args.name.clone(),
        role: String::new(),
        window_title: String::new(),
        app: args.app.clone(),
        clicks: 0,
        max_clicks: args.max_clicks,
        max_seconds: args.max_seconds,
        duration_ms: 0,
        stop: StopKind::Invalid,
        detail: String::new(),
        target: None,
        fresh: None,
        clamped: args.clamped.clone(),
        given_max_clicks: args.given_max_clicks,
        given_max_seconds: args.given_max_seconds,
        user_input_watch: false,
        look_checked: false,
    };

    let snap = match driver.initial_snapshot(args.app.as_deref()).await {
        Ok(s) => s,
        Err(e) => {
            report.stop = StopKind::NotRun;
            report.detail = e;
            report.duration_ms = driver.now_ms().saturating_sub(started_ms);
            return report;
        }
    };
    report.fresh = Some(snap.clone());
    report.window_title = snap.window.title.clone();
    if snap.is_excluded_window {
        report.stop = StopKind::NotRun;
        report.detail = "the target window is excluded by privacy settings".into();
        report.duration_ms = driver.now_ms().saturating_sub(started_ms);
        return report;
    }
    let hwnd = snap.window.hwnd;

    let index = match resolve_initial_control(&args.name, args.id.as_deref(), &snap) {
        Ok(i) => i,
        Err(e) => {
            report.stop = if e.starts_with("ambiguous") || e.starts_with("element ") {
                StopKind::Invalid
            } else {
                StopKind::NotRun
            };
            report.detail = e;
            report.duration_ms = driver.now_ms().saturating_sub(started_ms);
            return report;
        }
    };
    let Some(frame) = driver.capture_frame(hwnd, snap.window.rect) else {
        report.stop = StopKind::NoPicture;
        report.detail = "no screen picture of the window could be captured to check the control's look (grant Screen Recording); nothing was clicked".into();
        report.duration_ms = driver.now_ms().saturating_sub(started_ms);
        return report;
    };
    let kept = match take_control(&snap, index, &frame) {
        Ok(k) => k,
        Err(e) => {
            report.stop = StopKind::NotRun;
            report.detail = e;
            report.duration_ms = driver.now_ms().saturating_sub(started_ms);
            return report;
        }
    };
    report.name = kept.name.clone();
    report.role = kept.role.clone();
    report.target = Some(ControlSummary {
        name: kept.name.clone(),
        role: kept.role.clone(),
        window_title: snap.window.title.clone(),
        rect: kept.rect,
        center: kept.center,
    });
    report.user_input_watch = driver.desktop_idle_seconds().is_some();
    report.look_checked = true;

    if let Some(cond) = &args.down {
        if tree_has_condition(&tree_text(&snap), cond) {
            report.stop = StopKind::ConditionAlreadyMet;
            report.detail = format!("the tree already shows \"{cond}\"; nothing was clicked");
            report.duration_ms = driver.now_ms().saturating_sub(started_ms);
            return report;
        }
    }

    let ask = ControlAsk {
        element_id: kept.element_id.clone(),
        name: kept.name.clone(),
        role: kept.role.clone(),
    };
    if let Some(label) = driver.approval_label(&ask, &snap) {
        let approved = driver
            .approve(
                ApprovalAsk {
                    label,
                    name: kept.name.clone(),
                    role: kept.role.clone(),
                    max_clicks: args.max_clicks,
                    max_seconds: args.max_seconds,
                },
                &ask,
                &snap,
            )
            .await;
        if !approved {
            report.stop = StopKind::Refused;
            report.detail = format!("the user did not approve clicking \"{}\" repeatedly", kept.name);
            report.duration_ms = driver.now_ms().saturating_sub(started_ms);
            return report;
        }
    }

    let grace_until_ms = driver.now_ms() + GRACE_MS;
    let mut own_spans: Vec<(u64, u64)> = Vec::new();
    let mut last_click_at: Option<u64> = None;
    let mut expected_pointer: Option<(i32, i32)> = None;
    let mut clicks = 0usize;
    let mut stop: Option<(StopKind, String)> = None;

    loop {
        if stop.is_some() {
            break;
        }
        if let Some(s) = pre_click_stop(driver, args, started_ms, clicks, grace_until_ms, &own_spans) {
            stop = Some(s);
            break;
        }
        let Some(fresh) = driver.fresh_snapshot(hwnd).await else {
            stop = Some((
                StopKind::WindowGone,
                "the window tree could not be read (the window may have closed)".into(),
            ));
            break;
        };
        report.fresh = Some(fresh.clone());
        if let Some(why) = window_changed(&kept.window, &fresh, hwnd) {
            stop = Some((StopKind::WindowChanged, why));
            break;
        }
        if driver.foreground_hwnd() != Some(hwnd) {
            stop = Some((
                StopKind::WindowBackground,
                "the bound window is not in the foreground".into(),
            ));
            break;
        }
        if let Some(why) = new_dialog(&kept.dialogs, &fresh) {
            stop = Some((StopKind::Dialog, why));
            break;
        }
        if let Some(cond) = &args.down {
            if tree_has_condition(&tree_text(&fresh), cond) {
                stop = Some((StopKind::ConditionMet, format!("the tree now shows \"{cond}\"")));
                break;
            }
        }
        let verified = match verify_control(&kept, &fresh) {
            Ok(v) => v,
            Err(change) => {
                stop = Some((change.stop_kind(), change.describe(&kept.name, &kept.role)));
                break;
            }
        };
        let Some(frame) = driver.capture_frame(hwnd, fresh.window.rect) else {
            stop = Some((
                StopKind::NoPicture,
                "no screen picture of the window could be captured to check the control's look".into(),
            ));
            break;
        };
        let look = compare_look(&kept.look, &frame, verified.rect);
        if !look.same {
            if !look.geometry_ok {
                stop = Some((
                    StopKind::WindowChanged,
                    "the screen picture changed size or place".into(),
                ));
                break;
            }
            let now = driver.now_ms();
            if let Some(deadline) = last_click_at.map(|t| t + LOOK_SETTLE_MS).filter(|&d| now < d) {
                if !driver.sleep_ms(deadline - now).await {
                    stop = Some(
                        driver
                            .interruption()
                            .map(interrupt_stop)
                            .unwrap_or((StopKind::Stopped, "Cancelled by user".into())),
                    );
                    break;
                }
                continue;
            }
            stop = Some((
                StopKind::TargetChanged,
                ControlChange::Look { shape: look.shape, tone: look.tone }.describe(&kept.name, &kept.role),
            ));
            break;
        }
        let center = match click_point_in_window(fresh.window.rect, verified.rect) {
            Ok(c) => c,
            Err(e) => {
                stop = Some((StopKind::Refused, e));
                break;
            }
        };
        if let Some(last) = last_click_at {
            let now = driver.now_ms();
            if now < last + MIN_CLICK_GAP_MS {
                let wait = last + MIN_CLICK_GAP_MS - now;
                if !driver.sleep_ms(wait).await {
                    let s = driver
                        .interruption()
                        .map(interrupt_stop)
                        .unwrap_or((StopKind::Stopped, "Cancelled by user".into()));
                    stop = Some(s);
                    break;
                }
            }
        }
        if let Some(s) = pre_click_stop(driver, args, started_ms, clicks, grace_until_ms, &own_spans) {
            stop = Some(s);
            break;
        }
        let ptr_now = driver.pointer_pos();
        if let (Some(expected), Some(cur)) = (expected_pointer, ptr_now) {
            if expected != cur {
                stop = Some((StopKind::UserInput, "the pointer moved".into()));
                break;
            }
        }
        let click_start = driver.now_ms();
        let request = ClickRequest {
            element_id: verified.id.clone(),
            name: verified.raw_name.clone(),
            role: verified.role.clone(),
            rect: verified.rect,
            center,
            click_index: clicks + 1,
            snap: fresh.clone(),
        };
        let result = driver.execute_click(request).await;
        let click_end = driver.now_ms();
        own_spans.push((click_start, click_end));
        match result {
            Ok(outcome) => {
                clicks += 1;
                report.clicks = clicks;
                last_click_at = Some(driver.now_ms());
                expected_pointer = driver.pointer_pos();
                if outcome.aborted_by_user {
                    stop = Some((StopKind::UserInput, "the cursor was overridden".into()));
                    break;
                }
            }
            Err(err) => {
                let kind = if err.contains("Cancelled by user") {
                    StopKind::Stopped
                } else {
                    StopKind::ClickFailed
                };
                stop = Some((kind, err));
                break;
            }
        }
    }

    let (kind, detail) = stop.unwrap_or((StopKind::Stopped, "stopped".into()));
    report.stop = kind;
    report.detail = detail;
    report.duration_ms = driver.now_ms().saturating_sub(started_ms);

    if clicks > 0
        && matches!(
            kind,
            StopKind::LimitClicks
                | StopKind::LimitSeconds
                | StopKind::UserInput
                | StopKind::Escape
                | StopKind::Stopped
                | StopKind::Paused
                | StopKind::Steered
                | StopKind::ClickFailed
                | StopKind::Refused
        )
    {
        if let Some(fresh) = driver.fresh_snapshot(hwnd).await {
            report.fresh = Some(fresh);
        }
    }
    report
}

impl fmt::Display for StopKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// Seconds since the last mouse, keyboard or trackpad input on this Mac (CoreGraphics), or
/// `None` where the desktop's idle time cannot be read.
#[cfg(target_os = "macos")]
pub fn desktop_idle_seconds() -> Option<f64> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: u32, event_type: u32) -> f64;
    }
    let secs = unsafe { CGEventSourceSecondsSinceLastEventType(0, 0xFFFF_FFFF) };
    (secs.is_finite() && secs >= 0.0).then_some(secs)
}

#[cfg(not(target_os = "macos"))]
pub fn desktop_idle_seconds() -> Option<f64> {
    None
}

/// Key events, scroll-wheel turns and right/other mouse-button presses (what our left clicks never
/// send), read from the HID system state; `None` where they cannot be read.
#[cfg(target_os = "macos")]
pub fn user_only_input() -> Option<UserOnlyInput> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: u32, event_type: u32) -> f64;
    }
    fn since(types: &[u32]) -> Option<f64> {
        let mut best = f64::INFINITY;
        for &event_type in types {
            let secs = unsafe { CGEventSourceSecondsSinceLastEventType(1, event_type) };
            if secs.is_finite() && secs >= 0.0 && secs < best {
                best = secs;
            }
        }
        best.is_finite().then_some(best)
    }
    Some(UserOnlyInput {
        key_seconds: since(&[10, 11, 12])?,
        scroll_seconds: since(&[22])?,
        other_button_seconds: since(&[3, 4, 7, 25, 26, 27])?,
    })
}

#[cfg(not(target_os = "macos"))]
pub fn user_only_input() -> Option<UserOnlyInput> {
    None
}

#[cfg(target_os = "macos")]
pub fn left_button_down() -> Option<bool> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceButtonState(state: u32, button: u32) -> bool;
    }
    Some(unsafe { CGEventSourceButtonState(1, 0) })
}

#[cfg(not(target_os = "macos"))]
pub fn left_button_down() -> Option<bool> {
    None
}

/// Whether the user is holding Esc right now (Rashy's emergency escape).
pub fn escape_down() -> bool {
    #[cfg(target_os = "macos")]
    {
        !rashy_cursor::is_synthetic_escape_active() && rashy_cursor::panel::escape_down()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rashy_uia::{UiAction, WindowInfo};
    use serde_json::json;
    use std::collections::VecDeque;
    use std::time::Instant;

    const WIN: Rect = Rect { left: 100, top: 100, right: 620, bottom: 460 };
    const BTN: Rect = Rect { left: 300, top: 260, right: 380, bottom: 300 };
    const ROW_TEXT: Rect = Rect { left: 400, top: 262, right: 500, bottom: 296 };
    const CLOCK: Rect = Rect { left: 520, top: 262, right: 610, bottom: 296 };

    fn btn(id: &str, name: &str, rect: Rect) -> UiNode {
        UiNode {
            id: id.into(),
            role: "btn".into(),
            name: name.into(),
            rect,
            is_enabled: true,
            actions: vec![UiAction::Invoke],
            ..Default::default()
        }
    }

    fn text_node(id: &str, name: &str, rect: Rect) -> UiNode {
        UiNode {
            id: id.into(),
            role: "text".into(),
            name: name.into(),
            rect,
            is_enabled: true,
            ..Default::default()
        }
    }

    fn counter_snap(count: &str, clock: &str) -> UiSnapshot {
        UiSnapshot {
            window: WindowInfo {
                hwnd: 42,
                title: "Counter".into(),
                process_name: "Browser".into(),
                rect: WIN,
                is_foreground: true,
                ..Default::default()
            },
            nodes: vec![
                text_node("e0", &format!("Count: {count}"), Rect { left: 300, top: 180, right: 420, bottom: 220 }),
                btn("e1", "+", BTN),
                text_node("e2", "Status: running", ROW_TEXT),
                text_node("e3", &format!("Clock {clock}"), CLOCK),
                text_node("e4", "Other controls: Back, Menu, Help", Rect { left: 120, top: 380, right: 420, bottom: 410 }),
            ],
            ..Default::default()
        }
    }

    fn paint_rect(frame: &mut FrameImage, r: Rect, color: [u8; 3]) {
        let (l, t, rr, b) = (r.left - frame.left, r.top - frame.top, r.right - frame.left, r.bottom - frame.top);
        for y in t.max(0)..b.min(frame.height as i32) {
            for x in l.max(0)..rr.min(frame.width as i32) {
                let i = ((y as usize) * frame.width as usize + x as usize) * 3;
                frame.rgb[i..i + 3].copy_from_slice(&color);
            }
        }
    }

    fn paint_button(frame: &mut FrameImage, r: Rect, face: [u8; 3], ink: [u8; 3]) {
        paint_rect(frame, r, face);
        paint_rect(frame, Rect { left: r.left + 8, top: r.top + 8, right: r.right - 8, bottom: r.top + 12 }, ink);
        paint_rect(frame, Rect { left: r.left + 12, top: r.top + 20, right: r.right - 12, bottom: r.top + 24 }, ink);
        paint_rect(frame, Rect { left: r.left + 18, top: r.top + 28, right: r.left + 24, bottom: r.top + 32 }, ink);
    }

    fn base_frame() -> FrameImage {
        let w = WIN.width() as u32;
        let h = WIN.height() as u32;
        let mut frame = FrameImage {
            width: w,
            height: h,
            left: WIN.left,
            top: WIN.top,
            width_pts: WIN.width(),
            height_pts: WIN.height(),
            rgb: vec![245; (w * h * 3) as usize],
        };
        paint_button(&mut frame, BTN, [220, 220, 220], [40, 40, 40]);
        frame
    }

    type ClickHook = Box<dyn FnMut(usize, &mut UiSnapshot, &mut FrameImage) + Send>;

    struct FakeWatch {
        clock_ms: u64,
        snapshot_ms: u64,
        click_ms: u64,
        frame_ms: u64,
        current: UiSnapshot,
        default_frame: FrameImage,
        frames: VecDeque<Option<FrameImage>>,
        pointers: VecDeque<Option<(i32, i32)>>,
        pointer: Option<(i32, i32)>,
        clicks: Vec<ClickRequest>,
        approvals: Vec<String>,
        approval_label: Option<String>,
        approve_result: bool,
        after_click: Option<ClickHook>,
        interrupt_after: Option<(usize, Interrupt)>,
        escape_after_clicks: Option<usize>,
        idle_seconds: Option<f64>,
        idle_after_clicks: Option<(usize, f64)>,
        foreground: Option<isize>,
        foreground_after_clicks: Option<(usize, Option<isize>)>,
        capture_none_at: Option<usize>,
        captures: usize,
        initial_error: Option<String>,
        click_error_at: Option<usize>,
        aborted_click_at: Option<usize>,
        sleep_calls: Vec<u64>,
        capture_hook: Option<Box<dyn FnMut(usize, &mut FrameImage) + Send>>,
        user_only_after_clicks: Option<(usize, UserOnlyInput)>,
        left_down_after_clicks: Option<(usize, bool)>,
    }

    impl FakeWatch {
        fn new(snap: UiSnapshot) -> Self {
            let foreground = Some(snap.window.hwnd);
            Self {
                clock_ms: 0,
                snapshot_ms: 30,
                click_ms: 50,
                frame_ms: 1,
                current: snap,
                default_frame: base_frame(),
                frames: VecDeque::new(),
                pointers: VecDeque::new(),
                pointer: Some((10, 10)),
                clicks: Vec::new(),
                approvals: Vec::new(),
                approval_label: None,
                approve_result: true,
                after_click: None,
                interrupt_after: None,
                escape_after_clicks: None,
                idle_seconds: Some(100.0),
                idle_after_clicks: None,
                foreground,
                foreground_after_clicks: None,
                capture_none_at: None,
                captures: 0,
                initial_error: None,
                click_error_at: None,
                aborted_click_at: None,
                sleep_calls: Vec::new(),
                capture_hook: None,
                user_only_after_clicks: None,
                left_down_after_clicks: None,
            }
        }
    }

    impl WatchDriver for FakeWatch {
        fn now_ms(&mut self) -> u64 {
            self.clock_ms
        }

        async fn sleep_ms(&mut self, ms: u64) -> bool {
            self.sleep_calls.push(ms);
            self.clock_ms += ms;
            true
        }

        async fn initial_snapshot(&mut self, _app: Option<&str>) -> Result<UiSnapshot, String> {
            self.clock_ms += self.snapshot_ms;
            if let Some(err) = &self.initial_error {
                return Err(err.clone());
            }
            Ok(self.current.clone())
        }

        async fn fresh_snapshot(&mut self, _hwnd: isize) -> Option<UiSnapshot> {
            self.clock_ms += self.snapshot_ms;
            Some(self.current.clone())
        }

        fn capture_frame(&mut self, _hwnd: isize, _rect: Rect) -> Option<FrameImage> {
            self.clock_ms += self.frame_ms;
            self.captures += 1;
            if self.capture_none_at == Some(self.captures) {
                return None;
            }
            let mut frame = match self.frames.pop_front() {
                Some(None) => return None,
                Some(Some(f)) => f,
                None => self.default_frame.clone(),
            };
            if let Some(hook) = self.capture_hook.as_mut() {
                hook(self.captures, &mut frame);
            }
            Some(frame)
        }

        fn foreground_hwnd(&mut self) -> Option<isize> {
            if let Some((after, fg)) = self.foreground_after_clicks {
                if self.clicks.len() >= after {
                    return fg;
                }
            }
            self.foreground
        }

        fn pointer_pos(&mut self) -> Option<(i32, i32)> {
            if let Some(p) = self.pointers.pop_front() {
                return p;
            }
            self.pointer
        }

        fn desktop_idle_seconds(&mut self) -> Option<f64> {
            if let Some((after, idle)) = self.idle_after_clicks {
                if self.clicks.len() >= after {
                    return Some(idle);
                }
            }
            self.idle_seconds
        }

        fn user_only_input(&mut self) -> Option<UserOnlyInput> {
            if let Some((after, kinds)) = self.user_only_after_clicks {
                if self.clicks.len() >= after {
                    return Some(kinds);
                }
            }
            None
        }

        fn left_button_down(&mut self) -> Option<bool> {
            if let Some((after, down)) = self.left_down_after_clicks {
                if self.clicks.len() >= after {
                    return Some(down);
                }
            }
            None
        }

        fn escape_down(&mut self) -> bool {
            self.escape_after_clicks.is_some_and(|n| self.clicks.len() >= n)
        }

        fn interruption(&mut self) -> Option<Interrupt> {
            if let Some((after, it)) = self.interrupt_after {
                if self.clicks.len() >= after {
                    return Some(it);
                }
            }
            None
        }

        fn approval_label(&self, _control: &ControlAsk, _snap: &UiSnapshot) -> Option<String> {
            self.approval_label.clone()
        }

        async fn approve(&mut self, ask: ApprovalAsk, _control: &ControlAsk, _snap: &UiSnapshot) -> bool {
            self.approvals.push(ask.label);
            self.approve_result
        }

        async fn execute_click(&mut self, click: ClickRequest) -> Result<ClickOutcome, String> {
            self.clock_ms += self.click_ms;
            let n = self.clicks.len() + 1;
            if self.click_error_at == Some(n) {
                return Err("click target not found".into());
            }
            self.clicks.push(click);
            if let Some(hook) = self.after_click.as_mut() {
                hook(n, &mut self.current, &mut self.default_frame);
            }
            Ok(ClickOutcome {
                aborted_by_user: self.aborted_click_at == Some(n),
                summary: "Clicking \"+\"".into(),
                duration_ms: self.click_ms,
            })
        }
    }

    fn args(value: Value) -> WatchArgs {
        parse_watch_args(&value).unwrap()
    }

    // ---- happy paths and limits ----

    #[tokio::test]
    async fn happy_path_clicks_the_same_control_until_max_clicks() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        let a = args(json!({"name": "+", "max_clicks": 5}));
        let report = run_watch_click(&a, &mut fake).await;
        assert_eq!(report.clicks, 5);
        assert_eq!(report.stop, StopKind::LimitClicks);
        assert_eq!(fake.clicks.len(), 5);
        for click in &fake.clicks {
            assert_eq!(click.element_id, "e1");
            assert_eq!(click.role, "btn");
            assert_eq!(click.name, "+");
            assert_eq!(click.center, (340, 280));
            assert_eq!(click.rect, BTN);
            assert!(click.snap.window.rect.contains_point(click.center.0, click.center.1));
        }
        assert_eq!(
            fake.clicks.iter().map(|c| c.click_index).collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5]
        );
        // Clicks are spaced by at least the minimum gap.
        assert!(!fake.sleep_calls.is_empty(), "expected the min-gap sleep between clicks");
        assert!(report.fresh.is_some());
        let text = report.to_model_text();
        assert!(text.contains("clicked \"+\" 5 times"), "{text}");
        assert!(text.contains("the click limit was reached"), "{text}");
        assert!(text.contains("(max_clicks=5 you gave)"), "{text}");
        assert!(text.contains("Target: btn \"+\" at (340,280) in \"Counter\""), "{text}");
        assert!(text.contains("Fresh app state follows"), "{text}");
    }

    #[tokio::test]
    async fn stops_at_max_clicks_default_and_without_extra_clicks() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        let a = args(json!({"name": "+", "max_clicks": 3}));
        let report = run_watch_click(&a, &mut fake).await;
        assert_eq!(report.clicks, 3);
        assert_eq!(report.stop, StopKind::LimitClicks);
        assert_eq!(fake.clicks.len(), 3);
    }

    #[tokio::test]
    async fn stops_at_max_seconds() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.snapshot_ms = 400;
        fake.click_ms = 200;
        let a = args(json!({"name": "+", "max_seconds": 2.0, "max_clicks": 50}));
        let report = run_watch_click(&a, &mut fake).await;
        assert_eq!(report.stop, StopKind::LimitSeconds);
        assert_eq!(report.clicks, 2, "report: {}", report.to_model_text());
        assert_eq!(fake.clicks.len(), 2);
        let text = report.to_model_text();
        assert!(text.contains("the time limit was reached") && text.contains("max_seconds=2 you gave"), "{text}");
    }

    #[tokio::test]
    async fn stops_when_down_condition_is_reached_and_when_already_met() {
        let mut fake = FakeWatch::new(counter_snap("3", "14:02"));
        fake.after_click = Some(Box::new(|n, snap, _| {
            let next = 3usize.saturating_sub(n);
            snap.nodes[0].name = format!("Count: {next}");
        }));
        let a = args(json!({"name": "+", "down": {"tree_text": "0"}, "max_clicks": 50}));
        let report = run_watch_click(&a, &mut fake).await;
        assert_eq!(report.clicks, 3);
        assert_eq!(report.stop, StopKind::ConditionMet);
        assert!(report.detail.contains("\"0\""), "{}", report.detail);
        assert!(report.to_model_text().contains("the target condition was met"), "{}", report.to_model_text());
        assert!(report.stop.is_success());

        // Already showing the condition: nothing is clicked.
        let mut fake = FakeWatch::new(counter_snap("0", "14:02"));
        let report = run_watch_click(&a, &mut fake).await;
        assert_eq!(report.clicks, 0);
        assert_eq!(report.stop, StopKind::ConditionAlreadyMet);
        assert!(fake.clicks.is_empty());
        assert!(report.to_model_text().contains("NOT RUN"), "{}", report.to_model_text());

        // Numeric conditions need whole-number boundaries; string conditions ignore case.
        assert!(tree_has_condition("g1 text \"Count: 0\"", "0"));
        assert!(!tree_has_condition("g1 text \"Count: 10\"", "0"));
        assert!(!tree_has_condition("e0 btn \"+\"", "0"));
        assert!(!tree_has_condition("g1 text \"value 0.5\"", "0"));
        assert!(tree_has_condition("g1 text \"Saved: DONE\"", "done"));
        assert!(tree_has_condition("g1 text \"Score 12\"", "12"));
        assert!(!tree_has_condition("g1 text \"Score 120\"", "12"));
    }

    #[tokio::test]
    async fn clock_ticks_counter_and_title_numbers_do_not_stop_the_loop() {
        let mut snap = counter_snap("5", "14:02");
        snap.window.title = "Counter 0".into();
        let mut fake = FakeWatch::new(snap);
        fake.after_click = Some(Box::new(|n, snap, _| {
            snap.nodes[0].name = format!("Count: {}", 5 + n);
            snap.nodes[3].name = format!("Clock 14:{:02}", n);
            snap.window.title = format!("Counter {n}");
        }));
        let a = args(json!({"name": "+", "max_clicks": 4}));
        let report = run_watch_click(&a, &mut fake).await;
        assert_eq!(report.stop, StopKind::LimitClicks, "{}", report.to_model_text());
        assert_eq!(report.clicks, 4);
    }

    // ---- target change stops ----

    #[tokio::test]
    async fn stops_when_control_is_renamed() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.after_click = Some(Box::new(|n, snap, _| {
            if n == 2 {
                snap.nodes[1].name = "Done".into();
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert_eq!(report.stop, StopKind::TargetChanged);
        assert!(report.detail.contains("btn changed from \"+\" to \"Done\""), "{}", report.detail);
        let text = report.to_model_text();
        assert!(text.contains("the control changed or moved") && text.contains("from \"+\" to \"Done\""), "{text}");
    }

    #[tokio::test]
    async fn stops_when_control_moves_more_than_tolerance() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.after_click = Some(Box::new(|n, snap, _| {
            if n == 2 {
                snap.nodes[1].rect = Rect { left: BTN.left + 48, top: BTN.top, right: BTN.right + 48, bottom: BTN.bottom };
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert_eq!(report.stop, StopKind::TargetChanged);
        assert!(report.detail.contains("moved 48 px"), "{}", report.detail);
    }

    #[tokio::test]
    async fn stops_when_control_looks_different() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.after_click = Some(Box::new(|n, _snap, frame| {
            if n == 2 {
                paint_button(frame, BTN, [110, 110, 210], [10, 10, 60]);
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert_eq!(report.stop, StopKind::TargetChanged);
        assert!(report.detail.contains("no longer looks the same"), "{}", report.detail);
    }

    #[tokio::test]
    async fn a_brief_post_click_highlight_is_not_stopped_on() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        // Capture 1 is the look reference, 2 is before click 1, 3 is right after click 1
        // (the pressed highlight / focus ring flash); capture 4 is after the settle wait.
        fake.capture_hook = Some(Box::new(|n, frame| {
            if n == 3 {
                paint_button(frame, BTN, [110, 110, 210], [10, 10, 60]);
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 2})), &mut fake).await;
        assert_eq!(report.stop, StopKind::LimitClicks, "{}", report.to_model_text());
        assert_eq!(report.clicks, 2, "{}", report.to_model_text());
        assert!(fake.sleep_calls.iter().any(|&ms| ms >= LOOK_SETTLE_MS - 100), "{:?}", fake.sleep_calls);
    }

    #[tokio::test]
    async fn stops_when_control_is_disabled_or_missing() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.after_click = Some(Box::new(|n, snap, _| {
            if n == 1 {
                snap.nodes[1].is_enabled = false;
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 1);
        assert_eq!(report.stop, StopKind::TargetDisabled);
        assert!(report.detail.contains("became disabled"), "{}", report.detail);

        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.after_click = Some(Box::new(|n, snap, _| {
            if n == 1 {
                snap.nodes.remove(1);
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 1);
        assert_eq!(report.stop, StopKind::TargetMissing);
        assert!(report.detail.contains("no longer in the window tree"), "{}", report.detail);
    }

    #[tokio::test]
    async fn stops_when_row_text_changes() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.after_click = Some(Box::new(|n, snap, _| {
            if n == 2 {
                snap.nodes[2].name = "Status: stopped".into();
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert_eq!(report.stop, StopKind::TargetChanged);
        assert!(report.detail.contains("text beside it changed"), "{}", report.detail);
    }

    #[tokio::test]
    async fn stops_when_window_text_changes_much() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.after_click = Some(Box::new(|n, snap, _| {
            if n == 2 {
                snap.nodes[0].name = "Page two".into();
                snap.nodes[4].name = "A different page entirely".into();
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert_eq!(report.stop, StopKind::TargetChanged);
        assert!(report.detail.contains("most of the window's text changed"), "{}", report.detail);
    }

    // ---- dialog, window, background ----

    #[tokio::test]
    async fn stops_when_a_dialog_or_sheet_appears() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.after_click = Some(Box::new(|n, snap, _| {
            if n == 2 {
                snap.nodes.push(UiNode {
                    id: "e9".into(),
                    role: "dialog".into(),
                    name: "Confirm changes".into(),
                    layer: Some(UiLayer::Dialog),
                    rect: Rect { left: 200, top: 200, right: 500, bottom: 400 },
                    is_enabled: true,
                    ..Default::default()
                });
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert_eq!(report.stop, StopKind::Dialog);
        assert!(report.detail.contains("Confirm changes"), "{}", report.detail);
        assert!(report.to_model_text().contains("a dialog or sheet appeared"), "{}", report.to_model_text());

        // A dialog already open when the watch starts is not a new dialog.
        let mut snap = counter_snap("5", "14:02");
        snap.nodes.push(UiNode {
            id: "e9".into(),
            role: "dialog".into(),
            name: "Existing sheet".into(),
            layer: Some(UiLayer::Sheet),
            rect: Rect { left: 200, top: 200, right: 500, bottom: 400 },
            is_enabled: true,
            ..Default::default()
        });
        let mut fake = FakeWatch::new(snap);
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 2})), &mut fake).await;
        assert_eq!(report.stop, StopKind::LimitClicks, "{}", report.to_model_text());
        assert_eq!(report.clicks, 2);
    }

    #[tokio::test]
    async fn stops_when_window_changes_or_goes_to_background() {
        // Title change (not just digits).
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.after_click = Some(Box::new(|n, snap, _| {
            if n == 1 {
                snap.window.title = "Settings".into();
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 1);
        assert_eq!(report.stop, StopKind::WindowChanged);
        assert!(report.detail.contains("window title changed"), "{}", report.detail);

        // Size change.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.after_click = Some(Box::new(|n, snap, _| {
            if n == 1 {
                snap.window.rect.right += 60;
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 1);
        assert_eq!(report.stop, StopKind::WindowChanged);
        assert!(report.detail.contains("changed size"), "{}", report.detail);

        // App / window handle changed.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.after_click = Some(Box::new(|n, snap, _| {
            if n == 1 {
                snap.window.hwnd = 99;
            }
        }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 1);
        assert_eq!(report.stop, StopKind::WindowChanged);

        // Window goes to the background.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.foreground_after_clicks = Some((2, Some(777)));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert_eq!(report.stop, StopKind::WindowBackground);
        assert!(report.detail.contains("not in the foreground"), "{}", report.detail);

        // Window tree unreadable.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.initial_error = Some("no open window matches app \"Music\"".into());
        let report = run_watch_click(&args(json!({"name": "+", "app": "Music"})), &mut fake).await;
        assert_eq!(report.clicks, 0);
        assert_eq!(report.stop, StopKind::NotRun);
        assert!(report.to_model_text().contains("NOT RUN"), "{}", report.to_model_text());
    }

    // ---- pause, cancel, steer, user input, Esc ----

    #[tokio::test]
    async fn stops_on_cancel_pause_and_new_steer() {
        for (interrupt, kind) in [
            (Interrupt::Cancelled, StopKind::Stopped),
            (Interrupt::Paused, StopKind::Paused),
            (Interrupt::Steered, StopKind::Steered),
        ] {
            let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
            fake.interrupt_after = Some((2, interrupt));
            let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 20})), &mut fake).await;
            assert_eq!(report.clicks, 2, "{interrupt:?}: {}", report.to_model_text());
            assert_eq!(report.stop, kind, "{interrupt:?}");
            assert_eq!(fake.clicks.len(), 2);
        }
    }

    #[tokio::test]
    async fn stops_on_user_input_escape_and_pointer_move() {
        // Desktop idle time shows the user typed 90 ms before the check, between our own clicks
        // (and past the 500 ms grace after the approval).
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.snapshot_ms = 250;
        fake.idle_after_clicks = Some((2, 0.09));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 20})), &mut fake).await;
        assert_eq!(report.clicks, 2, "{}", report.to_model_text());
        assert_eq!(report.stop, StopKind::UserInput);
        assert!(report.detail.contains("last input"), "{}", report.detail);

        // Esc held.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.escape_after_clicks = Some(2);
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 20})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert_eq!(report.stop, StopKind::Escape);
        assert!(report.detail.contains("Esc"), "{}", report.detail);

        // Pointer moved between clicks (own clicks restore the pointer, so a new position is the user's).
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.pointers = [
            Some((10, 10)),
            Some((10, 10)),
            Some((10, 10)),
            Some((10, 10)),
            Some((99, 99)),
        ]
        .into_iter()
        .collect();
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 20})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert_eq!(report.stop, StopKind::UserInput);
        assert!(report.detail.contains("pointer moved"), "{}", report.detail);

        // Cursor override aborts the click.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.aborted_click_at = Some(2);
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 20})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert_eq!(report.stop, StopKind::UserInput);
        assert!(report.detail.contains("overridden"), "{}", report.detail);

        // When desktop idle time cannot be read the report says so.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.idle_seconds = None;
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 2})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert!(!report.user_input_watch);
        assert!(report.to_model_text().contains("desktop idle time could not be read"), "{}", report.to_model_text());
    }

    #[tokio::test]
    async fn stops_when_user_presses_a_key_scrolls_or_holds_a_button() {
        let key = UserOnlyInput { key_seconds: 0.2, scroll_seconds: 100.0, other_button_seconds: 100.0 };
        let scroll = UserOnlyInput { key_seconds: 100.0, scroll_seconds: 0.2, other_button_seconds: 100.0 };
        let other = UserOnlyInput { key_seconds: 100.0, scroll_seconds: 100.0, other_button_seconds: 0.2 };
        for (kinds, needle) in [
            (key, "a key was pressed"),
            (scroll, "the scroll wheel was turned"),
            (other, "the right or another mouse button was pressed"),
        ] {
            let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
            fake.snapshot_ms = 250;
            fake.user_only_after_clicks = Some((2, kinds));
            let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 20})), &mut fake).await;
            assert_eq!(report.clicks, 2, "{needle}: {}", report.to_model_text());
            assert_eq!(report.stop, StopKind::UserInput, "{needle}: {}", report.to_model_text());
            assert!(report.detail.contains(needle), "{}", report.detail);
        }

        // The left button held down is the user's: our own clicks are over by the time they return.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.snapshot_ms = 250;
        fake.left_down_after_clicks = Some((2, true));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 20})), &mut fake).await;
        assert_eq!(report.clicks, 2, "{}", report.to_model_text());
        assert_eq!(report.stop, StopKind::UserInput, "{}", report.to_model_text());
        assert!(report.detail.contains("left mouse button is held down"), "{}", report.detail);

        // Input within the grace after the approval is the answer's own release, not the user's.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.snapshot_ms = 50;
        fake.user_only_after_clicks = Some((0, UserOnlyInput { key_seconds: 0.05, scroll_seconds: 100.0, other_button_seconds: 100.0 }));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 2})), &mut fake).await;
        assert_eq!(report.stop, StopKind::LimitClicks, "{}", report.to_model_text());
        assert_eq!(report.clicks, 2);
    }

    // ---- safety and consent ----

    #[tokio::test]
    async fn refuses_to_click_a_control_outside_the_bound_window() {
        for rect in [
            // Center outside the window.
            Rect { left: 650, top: 260, right: 730, bottom: 300 },
            // Partly outside the window.
            Rect { left: 570, top: 260, right: 650, bottom: 300 },
        ] {
            let mut snap = counter_snap("5", "14:02");
            snap.nodes[1].rect = rect;
            let mut fake = FakeWatch::new(snap);
            let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 5})), &mut fake).await;
            assert_eq!(report.clicks, 0);
            assert!(fake.clicks.is_empty(), "no click may be sent for {rect:?}");
            assert_eq!(report.stop, StopKind::NotRun);
            assert!(report.detail.contains("outside the bound window"), "{}", report.detail);
            let text = report.to_model_text();
            assert!(text.contains("NOT RUN") && text.contains("Nothing was clicked"), "{text}");
        }

        // Window rect itself missing: refused too.
        let mut snap = counter_snap("5", "14:02");
        snap.window.rect = Rect::default();
        let mut fake = FakeWatch::new(snap);
        let report = run_watch_click(&args(json!({"name": "+"})), &mut fake).await;
        assert_eq!(report.clicks, 0);
        assert_eq!(report.stop, StopKind::NotRun);
        assert!(report.detail.contains("no on-screen bounds"), "{}", report.detail);
    }

    #[tokio::test]
    async fn never_clicks_the_windows_own_buttons_corner() {
        let corner = window_button_corner(WIN);
        let rect = Rect { left: corner.left + 8, top: corner.top + 8, right: corner.left + 60, bottom: corner.top + 30 };
        let mut snap = counter_snap("5", "14:02");
        snap.nodes[1].rect = rect;
        let mut fake = FakeWatch::new(snap);
        let report = run_watch_click(&args(json!({"name": "+"})), &mut fake).await;
        assert_eq!(report.clicks, 0);
        assert!(fake.clicks.is_empty());
        assert_eq!(report.stop, StopKind::NotRun);
        assert!(report.detail.contains("close, minimize or zoom"), "{}", report.detail);
    }

    #[tokio::test]
    async fn consent_is_asked_once_and_refusal_clicks_nothing() {
        // Consequential label: approved once, then clicks run to the limit without asking again.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.approval_label = Some("Send".into());
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 3})), &mut fake).await;
        assert_eq!(report.clicks, 3);
        assert_eq!(fake.approvals, vec!["Send".to_string()]);
        assert_eq!(report.stop, StopKind::LimitClicks);

        // Denied: nothing clicked and reported clearly.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.approval_label = Some("Delete".into());
        fake.approve_result = false;
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 3})), &mut fake).await;
        assert_eq!(report.clicks, 0);
        assert!(fake.clicks.is_empty());
        assert_eq!(report.stop, StopKind::Refused);
        assert!(report.detail.contains("did not approve"), "{}", report.detail);
        assert!(report.to_model_text().contains("NOT RUN"), "{}", report.to_model_text());
        assert_eq!(fake.approvals, vec!["Delete".to_string()]);

        // Nothing to approve: no consent call.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 2})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert!(fake.approvals.is_empty());
    }

    #[tokio::test]
    async fn target_resolution_by_id_name_and_mismatch() {
        // By id alone resolves to the node's visible label.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        let report = run_watch_click(&args(json!({"id": "e1", "max_clicks": 2})), &mut fake).await;
        assert_eq!(report.clicks, 2);
        assert_eq!(report.name, "+");
        assert!(fake.clicks.iter().all(|c| c.element_id == "e1"));

        // Id and name disagree: refused, nothing clicked.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        let report = run_watch_click(&args(json!({"id": "e1", "name": "Done"})), &mut fake).await;
        assert_eq!(report.clicks, 0);
        assert!(fake.clicks.is_empty());
        assert_eq!(report.stop, StopKind::Invalid);
        assert!(report.detail.contains("not \"Done\""), "{}", report.detail);

        // Stale id falls back to the label.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        let report = run_watch_click(&args(json!({"id": "e99", "name": "+", "max_clicks": 1})), &mut fake).await;
        assert_eq!(report.clicks, 1);

        // Two enabled controls with the same label: ambiguous, refused.
        let mut snap = counter_snap("5", "14:02");
        snap.nodes[1].name = "Go".into();
        snap.nodes.push(btn("e8", "Go", Rect { left: 120, top: 260, right: 200, bottom: 300 }));
        let mut fake = FakeWatch::new(snap);
        let report = run_watch_click(&args(json!({"name": "Go"})), &mut fake).await;
        assert_eq!(report.clicks, 0);
        assert!(fake.clicks.is_empty());
        assert_eq!(report.stop, StopKind::Invalid);
        assert!(report.detail.contains("ambiguous"), "{}", report.detail);

        // Unknown label: not run.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        let report = run_watch_click(&args(json!({"name": "Does not exist"})), &mut fake).await;
        assert_eq!(report.clicks, 0);
        assert_eq!(report.stop, StopKind::NotRun);
        assert!(report.detail.contains("no control"), "{}", report.detail);
    }

    #[tokio::test]
    async fn stops_when_picture_missing_or_click_fails() {
        // No picture at all: nothing is clicked.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.capture_none_at = Some(1);
        let report = run_watch_click(&args(json!({"name": "+"})), &mut fake).await;
        assert_eq!(report.clicks, 0);
        assert!(fake.clicks.is_empty());
        assert_eq!(report.stop, StopKind::NoPicture);
        assert!(report.to_model_text().contains("NOT RUN"), "{}", report.to_model_text());

        // Picture missing mid-loop: stops before the next click.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.capture_none_at = Some(3);
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 1);
        assert_eq!(report.stop, StopKind::NoPicture);

        // Executor click error stops the loop.
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.click_error_at = Some(2);
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 10})), &mut fake).await;
        assert_eq!(report.clicks, 1);
        assert_eq!(report.stop, StopKind::ClickFailed);
        assert!(report.detail.contains("click target not found"), "{}", report.detail);
    }

    // ---- argument parsing and limits ----

    #[test]
    fn parses_defaults_clamps_limits_and_rejects_bad_arguments() {
        let a = args(json!({"name": "Next"}));
        assert_eq!(a.max_seconds, 30.0);
        assert_eq!(a.max_clicks, 600);
        assert!(!a.given_max_seconds && !a.given_max_clicks);
        assert!(a.clamped.is_empty());
        assert_eq!(a.name, "Next");
        assert!(a.app.is_none() && a.id.is_none() && a.down.is_none());

        let a = args(json!({"app": "Counter", "name": "+", "max_seconds": 300, "max_clicks": 5000, "down": {"tree_text": "0"}}));
        assert_eq!(a.max_seconds, 120.0);
        assert_eq!(a.max_clicks, 1000);
        assert_eq!(a.app.as_deref(), Some("Counter"));
        assert_eq!(a.down.as_deref(), Some("0"));
        assert!(a.given_max_seconds && a.given_max_clicks);
        assert_eq!(a.clamped.len(), 2);
        assert!(a.clamped.iter().any(|n| n.contains("max_seconds 300") && n.contains("120")), "{:?}", a.clamped);
        assert!(a.clamped.iter().any(|n| n.contains("max_clicks 5000") && n.contains("1000")), "{:?}", a.clamped);

        let a = args(json!({"name": "Next", "down": "Zero"}));
        assert_eq!(a.down.as_deref(), Some("Zero"));
        let a = args(json!({"name": "Next", "max_seconds": 12.5, "max_clicks": 40}));
        assert_eq!(a.max_seconds, 12.5);
        assert_eq!(a.max_clicks, 40);
        assert!(!a.given_max_seconds || a.max_seconds == 12.5);

        for bad in [
            json!({}),
            json!({"app": "Counter"}),
            json!({"name": "  "}),
            json!({"name": "Next", "max_seconds": 0}),
            json!({"name": "Next", "max_seconds": -5}),
            json!({"name": "Next", "max_seconds": "ten"}),
            json!({"name": "Next", "max_clicks": 0}),
            json!({"name": "Next", "max_clicks": 1.5}),
            json!({"name": "Next", "max_clicks": "many"}),
            json!({"name": "Next", "down": {}}),
            json!({"name": "Next", "down": {"tree_text": ""}}),
            json!({"name": "Next", "down": 7}),
        ] {
            assert!(parse_watch_args(&bad).is_err(), "{bad} should be rejected");
        }
        assert!(parse_watch_args(&json!(["not", "an", "object"])).is_err());
        assert_eq!(parse_watch_args(&json!({"id": "e5"})).unwrap().name, "");
    }

    #[tokio::test]
    async fn a_clamped_limit_ends_the_run_and_is_reported() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        let a = args(json!({"name": "+", "max_seconds": 999, "max_clicks": 9000}));
        assert_eq!(a.max_seconds, 120.0);
        assert_eq!(a.max_clicks, 1000);
        fake.snapshot_ms = 1000;
        fake.click_ms = 1;
        let report = run_watch_click(&a, &mut fake).await;
        assert_eq!(report.stop, StopKind::LimitSeconds);
        let text = report.to_model_text();
        assert!(text.contains("max_seconds 999 was clamped to the maximum 120"), "{text}");
        assert!(text.contains("max_clicks 9000 was clamped to the maximum 1000"), "{text}");
        assert!(text.contains("Note:"), "{text}");
    }

    #[tokio::test]
    async fn click_gap_is_at_least_the_minimum() {
        let mut fake = FakeWatch::new(counter_snap("5", "14:02"));
        fake.click_ms = 10;
        fake.snapshot_ms = 1;
        fake.frame_ms = 1;
        let report = run_watch_click(&args(json!({"name": "+", "max_clicks": 3})), &mut fake).await;
        assert_eq!(report.clicks, 3);
        assert_eq!(report.stop, StopKind::LimitClicks);
        // Two gaps between three clicks; each sleep fills the remainder to MIN_CLICK_GAP_MS.
        assert_eq!(fake.sleep_calls.len(), 2, "{:?}", fake.sleep_calls);
        assert!(fake.sleep_calls.iter().all(|&ms| ms > 0 && ms <= MIN_CLICK_GAP_MS), "{:?}", fake.sleep_calls);
    }

    // ---- look comparison ----

    #[test]
    fn look_compare_ignores_small_noise_and_catches_color_or_geometry_changes() {
        let frame = base_frame();
        let template = build_look(&frame, BTN).unwrap();
        let check = compare_look(&template, &frame, BTN);
        assert!(check.same, "{check:?}");
        assert!(check.shape < 0.01 && check.tone < 0.01, "{check:?}");

        // Uniform rendering noise passes.
        let mut noisy = frame.clone();
        for px in noisy.rgb.chunks_exact_mut(3) {
            for c in px.iter_mut() {
                *c = c.saturating_add(2);
            }
        }
        assert!(compare_look(&template, &noisy, BTN).same);

        // A pressed/selected colour fails on tone and shape.
        let mut pressed = frame.clone();
        paint_button(&mut pressed, BTN, [110, 110, 210], [10, 10, 60]);
        let check = compare_look(&template, &pressed, BTN);
        assert!(!check.same && check.geometry_ok, "{check:?}");

        // A different picture geometry fails safe.
        let mut other = frame.clone();
        other.left += 12;
        let check = compare_look(&template, &other, BTN);
        assert!(!check.same && !check.geometry_ok, "{check:?}");

        // A control at the window's edge has no look template.
        let edge = Rect { left: WIN.left, top: WIN.top + 100, right: WIN.left + 60, bottom: WIN.top + 140 };
        assert!(build_look(&frame, edge).is_err());
    }

    // ---- live desktop smoke test (ignored; run with --ignored on a Mac with permissions) ----

    struct KillOnDrop(std::process::Child);

    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    struct LiveWatchDriver {
        started: Instant,
        engine: rashy_uia::UiaEngine,
        hwnd: isize,
    }

    impl WatchDriver for LiveWatchDriver {
        fn now_ms(&mut self) -> u64 {
            self.started.elapsed().as_millis() as u64
        }

        async fn sleep_ms(&mut self, ms: u64) -> bool {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            true
        }

        async fn initial_snapshot(&mut self, app: Option<&str>) -> Result<UiSnapshot, String> {
            let snap = self
                .engine
                .snapshot_window(self.hwnd, 160)
                .await
                .map_err(|e| format!("{e:#}"))?;
            if let Some(app) = app {
                if !crate::run_plan::app_matches(app, &snap) {
                    return Err(format!("window does not match app \"{app}\""));
                }
            }
            Ok(snap)
        }

        async fn fresh_snapshot(&mut self, hwnd: isize) -> Option<UiSnapshot> {
            self.engine.snapshot_window(hwnd, 160).await.ok()
        }

        fn capture_frame(&mut self, _hwnd: isize, rect: Rect) -> Option<FrameImage> {
            let raw = rashy_cursor::capture_raw_bgra_frame(
                rashy_cursor::ScreenResolution::P720,
                rashy_cursor::ScreenshotScope::Region {
                    left: rect.left,
                    top: rect.top,
                    width: rect.width(),
                    height: rect.height(),
                },
            )
            .ok()?;
            FrameImage::from_bgra(
                &raw.bgra,
                raw.width,
                raw.height,
                raw.orig_left,
                raw.orig_top,
                raw.orig_width,
                raw.orig_height,
            )
        }

        fn foreground_hwnd(&mut self) -> Option<isize> {
            rashy_cursor::foreground_window_rect().map(|w| w.0)
        }

        fn pointer_pos(&mut self) -> Option<(i32, i32)> {
            rashy_cursor::cursor_pos()
        }

        fn desktop_idle_seconds(&mut self) -> Option<f64> {
            desktop_idle_seconds()
        }

        fn user_only_input(&mut self) -> Option<UserOnlyInput> {
            user_only_input()
        }

        fn left_button_down(&mut self) -> Option<bool> {
            left_button_down()
        }

        fn escape_down(&mut self) -> bool {
            escape_down()
        }

        fn interruption(&mut self) -> Option<Interrupt> {
            None
        }

        fn approval_label(&self, _control: &ControlAsk, _snap: &UiSnapshot) -> Option<String> {
            None
        }

        async fn approve(&mut self, _ask: ApprovalAsk, _control: &ControlAsk, _snap: &UiSnapshot) -> bool {
            true
        }

        async fn execute_click(&mut self, click: ClickRequest) -> Result<ClickOutcome, String> {
            let t0 = Instant::now();
            rashy_cursor::mouse_click(click.snap.window.hwnd, click.center.0, click.center.1, false, false)
                .map_err(|e| format!("{e:#}"))?;
            Ok(ClickOutcome {
                aborted_by_user: false,
                summary: format!("Clicked {}", click.name),
                duration_ms: t0.elapsed().as_millis() as u64,
            })
        }
    }

    #[tokio::test]
    #[ignore = "live desktop smoke test: opens a local counter window and clicks it"]
    async fn live_smoke_watch_and_click_counter_window() {
        use std::process::Command;
        use std::time::Instant as StdInstant;
        let trusted = rashy_uia::ax::trusted();
        let recording = rashy_cursor::screenshot::can_record_screen();
        if !trusted || !recording {
            eprintln!("SKIPPED: Accessibility={trusted} ScreenRecording={recording}");
            return;
        }
        let exe = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default())
            .join(".capy/work/watch-smoke/CounterApp");
        assert!(exe.exists(), "counter app missing at {}", exe.display());
        let child = Command::new(&exe).spawn().expect("spawn CounterApp");
        let _guard = KillOnDrop(child);
        let engine = rashy_uia::UiaEngine::start().expect("start uia engine");
        let mut hwnd = None;
        for _ in 0..80 {
            if let Some(w) = engine
                .list_windows()
                .await
                .unwrap_or_default()
                .into_iter()
                .find(|w| w.title.contains("Rashy Watch Smoke"))
            {
                hwnd = Some(w.hwnd);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        }
        let hwnd = hwnd.expect("counter window did not appear");
        let _ = rashy_cursor::focus_window_by_hwnd(hwnd);
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        let mut driver = LiveWatchDriver { started: StdInstant::now(), engine, hwnd };
        let a = parse_watch_args(&json!({
            "app": "Rashy Watch Smoke",
            "name": "Add",
            "down": {"tree_text": "Count: 9"},
            "max_clicks": 10,
            "max_seconds": 20
        }))
        .unwrap();
        let report = run_watch_click(&a, &mut driver).await;
        let snap = driver.engine.snapshot_window(hwnd, 160).await.expect("final snapshot");
        eprintln!("LIVE SMOKE REPORT: {}", report.to_model_text());
        eprintln!("LIVE SMOKE FINAL TREE:\n{}", tree_text(&snap));
        assert_eq!(report.stop, StopKind::ConditionMet, "{}", report.to_model_text());
        assert_eq!(report.clicks, 4, "{}", report.to_model_text());
        assert!(tree_text(&snap).contains("Count: 9"), "{}", tree_text(&snap));
    }
}
