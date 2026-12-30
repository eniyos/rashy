//! Deterministic local effect checks and drag pre-flight validation.
//!
//! These helpers let the executor confirm or refute an action from local evidence
//! (DOM/AX diff, expected-text presence, before/after pixel diff of the acted region,
//! verified window state) before spending a model turn, and reject impossible drags
//! with an actionable message instead of posting silent no-op input.

use rashy_cursor::cv_watch::{LumaFrame, CV_H, CV_W};
use rashy_uia::{Rect, UiSnapshot};
use serde_json::Value;
use std::fmt;

/// Maximum number of drag attempts per tool call (initial attempt + one automatic retry).
pub const MAX_DRAG_ATTEMPTS: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectVerdict {
    Confirmed(String),
    Unchanged(String),
    Ambiguous,
}

impl EffectVerdict {
    pub fn is_confirmed(&self) -> bool {
        matches!(self, Self::Confirmed(_))
    }

    pub fn evidence(&self) -> Option<&str> {
        match self {
            Self::Confirmed(s) | Self::Unchanged(s) => Some(s.as_str()),
            Self::Ambiguous => None,
        }
    }
}

/// Whether `expected` (e.g. typed draft text) now appears in a DOM node name or value.
pub fn expected_text_present(snap: &UiSnapshot, expected: &str) -> bool {
    let needle = expected.trim().to_lowercase();
    if needle.is_empty() {
        return false;
    }
    snap.nodes.iter().any(|n| {
        n.name.to_lowercase().contains(&needle)
            || n.value
                .as_deref()
                .is_some_and(|v| v.to_lowercase().contains(&needle))
    })
}

/// Screen-space rectangle acted on by a tool call, derived from its args or the snapshot.
pub fn action_rect(args: &Value, snap: Option<&UiSnapshot>) -> Option<Rect> {
    let int = |key: &str| args.get(key).and_then(|v| v.as_i64()).map(|v| v as i32);
    if let (Some(x), Some(y)) = (int("x"), int("y")) {
        return Some(Rect {
            left: x - 16,
            top: y - 16,
            right: x + 16,
            bottom: y + 16,
        });
    }
    if let (Some(fx), Some(fy)) = (int("from_x").or_else(|| int("start_x")), int("from_y").or_else(|| int("start_y"))) {
        let tx = int("to_x").or_else(|| int("end_x")).or_else(|| int("dx").map(|d| fx + d)).unwrap_or(fx);
        let ty = int("to_y").or_else(|| int("end_y")).or_else(|| int("dy").map(|d| fy + d)).unwrap_or(fy);
        return Some(Rect {
            left: fx.min(tx) - 8,
            top: fy.min(ty) - 8,
            right: fx.max(tx) + 8,
            bottom: fy.max(ty) + 8,
        });
    }
    if let Some(snap) = snap {
        let id = args.get("id").and_then(|v| v.as_str());
        let name = args.get("name").and_then(|v| v.as_str());
        if id.is_some() || name.is_some() {
            if let Some(node) = snap.find_node(id, name) {
                if !node.rect.is_empty() {
                    return Some(node.rect);
                }
            }
        }
        if let Some(focused) = snap.nodes.iter().find(|n| n.has_focus && !n.rect.is_empty()) {
            if args.get("text").is_some() {
                return Some(focused.rect);
            }
        }
        if !snap.window.rect.is_empty() {
            return Some(snap.window.rect);
        }
    }
    if args.get("text").is_some() {
        return None;
    }
    None
}

/// Compares the acted region (padded) between two 96x54 CV luma frames of the same window.
/// Returns `None` when the frames cannot be compared (different window/bounds/empty region).
pub fn region_changed(before: &LumaFrame, after: &LumaFrame, rect: Rect, pad: i32) -> Option<bool> {
    if before.hwnd != 0 && after.hwnd != 0 && before.hwnd != after.hwnd {
        return None;
    }
    let (bl, bt, bw, bh) = before.region.unwrap_or(before.bounds);
    let (al, at, aw, ah) = after.region.unwrap_or(after.bounds);
    if (bl, bt, bw, bh) != (al, at, aw, ah) || bw <= 0 || bh <= 0 {
        return None;
    }
    if before.luma.len() < CV_W * CV_H || after.luma.len() < CV_W * CV_H {
        return None;
    }
    let left = (rect.left.min(rect.right) - pad.max(0)) as f32;
    let top = (rect.top.min(rect.bottom) - pad.max(0)) as f32;
    let right = (rect.left.max(rect.right) + pad.max(0)) as f32;
    let bottom = (rect.top.max(rect.bottom) + pad.max(0)) as f32;
    let to_x = |x: f32, round_up: bool| {
        let ratio = (x - bl as f32) / bw as f32 * CV_W as f32;
        let rounded = if round_up { ratio.ceil() } else { ratio.floor() };
        rounded.clamp(0.0, CV_W as f32) as usize
    };
    let to_y = |y: f32, round_up: bool| {
        let ratio = (y - bt as f32) / bh as f32 * CV_H as f32;
        let rounded = if round_up { ratio.ceil() } else { ratio.floor() };
        rounded.clamp(0.0, CV_H as f32) as usize
    };
    let x0 = to_x(left, false).min(CV_W - 1);
    let y0 = to_y(top, false).min(CV_H - 1);
    let x1 = to_x(right, true).max(x0 + 1).min(CV_W);
    let y1 = to_y(bottom, true).max(y0 + 1).min(CV_H);
    let mut sum = 0u64;
    let mut max = 0u8;
    let mut changed = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = y * CV_W + x;
            let d = before.luma[idx].abs_diff(after.luma[idx]);
            sum += d as u64;
            max = max.max(d);
            if d >= 12 {
                changed += 1;
            }
        }
    }
    let count = ((x1 - x0) * (y1 - y0)) as u64;
    if count == 0 {
        return None;
    }
    let mean = sum as f32 / count as f32;
    let changed_fraction = changed as f32 / count as f32;
    Some(mean >= 3.0 || max >= 24 || changed_fraction >= 0.02)
}

/// Combines local evidence into one verdict for an executed mutating action.
#[allow(clippy::too_many_arguments)]
pub fn classify_effect(
    tool: &str,
    args: &Value,
    before_snap: Option<&UiSnapshot>,
    after_snap: Option<&UiSnapshot>,
    region_change: Option<bool>,
    dom_changed: bool,
    cv_saw_change: bool,
    window_verified: bool,
) -> EffectVerdict {
    if window_verified {
        return EffectVerdict::Confirmed("window state verified".into());
    }
    if tool == "type_text" {
        if let (Some(expected), Some(after)) = (args.get("text").and_then(|v| v.as_str()), after_snap) {
            if !expected.trim().is_empty() {
                if expected_text_present(after, expected) {
                    return EffectVerdict::Confirmed("expected text present in DOM".into());
                }
                let had_before = before_snap.is_some_and(|b| expected_text_present(b, expected));
                if !had_before && region_change == Some(false) && !dom_changed && !cv_saw_change {
                    return EffectVerdict::Unchanged("expected text missing from DOM and acted region unchanged".into());
                }
                if !had_before && region_change.is_none() && !dom_changed && !cv_saw_change {
                    return EffectVerdict::Ambiguous;
                }
            }
        }
    }
    if region_change == Some(true) {
        return EffectVerdict::Confirmed("acted region pixels changed".into());
    }
    if dom_changed {
        return EffectVerdict::Confirmed("DOM/AX changed".into());
    }
    if cv_saw_change {
        return EffectVerdict::Confirmed("screen changed".into());
    }
    if region_change == Some(false) {
        return EffectVerdict::Unchanged("acted region pixels unchanged".into());
    }
    EffectVerdict::Ambiguous
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DragIssue {
    EmptyDrag,
    StartOutside { x: i32, y: i32, bounds: Rect },
    EndOutside { x: i32, y: i32, bounds: Rect },
    NotDraggable { x: i32, y: i32, role: String, label: String },
    ProtectedStart { x: i32, y: i32 },
}

impl fmt::Display for DragIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyDrag => write!(f, "drag has zero distance — nothing to drag"),
            Self::StartOutside { x, y, bounds } => write!(
                f,
                "drag start ({x},{y}) is outside the active window [{}..{}, {}..{}] — re-read live bounds and coordinates before dragging",
                bounds.left, bounds.right, bounds.top, bounds.bottom
            ),
            Self::EndOutside { x, y, bounds } => write!(
                f,
                "drag end ({x},{y}) is outside the active window [{}..{}, {}..{}] — use live coordinates inside the window",
                bounds.left, bounds.right, bounds.top, bounds.bottom
            ),
            Self::NotDraggable { x, y, role, label } => {
                let target = if label.trim().is_empty() {
                    format!("a '{role}' control")
                } else {
                    format!("a '{role}' control \"{}\"", label.trim())
                };
                write!(
                    f,
                    "drag target at ({x},{y}) is {target}: drag target not draggable — use click/scroll instead, or start the drag on a canvas/image/slider/handle"
                )
            }
            Self::ProtectedStart { x, y } => write!(
                f,
                "drag target at ({x},{y}) is a protected field and cannot be dragged — use click/type instead"
            ),
        }
    }
}

pub struct DragPreflight {
    pub from: (i32, i32),
    pub to: (i32, i32),
    /// Relative/middle-button drags keep mouse capture after leaving the window.
    pub relative: bool,
    /// 3D/canvas apps allow arbitrary drags on their viewport.
    pub canvas_app: bool,
}

fn inside(bounds: Rect, x: i32, y: i32) -> bool {
    x >= bounds.left && x <= bounds.right && y >= bounds.top && y <= bounds.bottom
}

const NON_DRAGGABLE_ROLES: &[&str] = &[
    "btn",
    "button",
    "tab",
    "checkbox",
    "radio",
    "switch",
    "toggle",
    "combo",
    "combobox",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "stepper",
    "incrementor",
];

/// Hit-tests the drag endpoints against live window bounds and checks that the element
/// under the start point can actually be dragged.
pub fn drag_preflight(
    drag: &DragPreflight,
    snap: Option<&UiSnapshot>,
    live_bounds: Option<Rect>,
) -> Result<(), DragIssue> {
    let (fx, fy) = drag.from;
    let (tx, ty) = drag.to;
    if fx == tx && fy == ty {
        return Err(DragIssue::EmptyDrag);
    }
    let bounds = live_bounds
        .filter(|r| !r.is_empty())
        .or_else(|| snap.map(|s| s.window.rect).filter(|r| !r.is_empty()));
    if let Some(bounds) = bounds {
        if !inside(bounds, fx, fy) {
            return Err(DragIssue::StartOutside { x: fx, y: fy, bounds });
        }
        if !drag.relative && !drag.canvas_app && !inside(bounds, tx, ty) {
            return Err(DragIssue::EndOutside { x: tx, y: ty, bounds });
        }
    }
    if drag.canvas_app || drag.relative {
        return Ok(());
    }
    let Some(snap) = snap else { return Ok(()) };
    // Smallest (topmost) visible node containing the start point.
    let under = snap
        .nodes
        .iter()
        .filter(|n| {
            !n.rect.is_empty()
                && !matches!(n.role.as_str(), "win" | "window" | "doc" | "pane" | "group")
                && fx >= n.rect.left
                && fx <= n.rect.right
                && fy >= n.rect.top
                && fy <= n.rect.bottom
        })
        .min_by_key(|n| n.rect.area());
    let Some(node) = under else { return Ok(()) };
    if node.is_protected {
        return Err(DragIssue::ProtectedStart { x: fx, y: fy });
    }
    let role = node.role.trim().to_ascii_lowercase();
    if NON_DRAGGABLE_ROLES.contains(&role.as_str()) {
        return Err(DragIssue::NotDraggable {
            x: fx,
            y: fy,
            role,
            label: node.name.clone(),
        });
    }
    Ok(())
}

/// Whether another drag attempt is allowed for the given zero-based attempt counter.
pub fn should_retry_drag(attempt: u8) -> bool {
    attempt + 1 < MAX_DRAG_ATTEMPTS
}

#[cfg(test)]
mod tests {
    use super::*;
    use rashy_cursor::cv_watch::{LumaFrame, CV_H, CV_W};
    use rashy_uia::{Rect, UiNode, WindowInfo};
    use serde_json::json;

    fn frame(hwnd: isize, bounds: (i32, i32, i32, i32), luma: Vec<u8>) -> LumaFrame {
        LumaFrame::from_luma(hwnd, bounds, luma)
    }

    #[test]
    fn region_changed_detects_changes_only_inside_the_acted_rect() {
        let bounds = (0, 0, 960, 540); // 10 points per CV pixel
        let before = frame(1, bounds, vec![10; CV_W * CV_H]);
        let mut after_luma = vec![10; CV_W * CV_H];
        // Change only the top-left 96x54 points region -> CV pixels (0..10, 0..6)
        for y in 0..6 {
            for x in 0..10 {
                after_luma[y * CV_W + x] = 200;
            }
        }
        let after = frame(1, bounds, after_luma);
        let acted = Rect { left: 0, top: 0, right: 100, bottom: 60 };
        assert_eq!(region_changed(&before, &after, acted, 4), Some(true));
        let elsewhere = Rect { left: 600, top: 300, right: 800, bottom: 400 };
        assert_eq!(region_changed(&before, &after, elsewhere, 4), Some(false));
        // Incomparable frames are ambiguous (None).
        let other_window = frame(2, bounds, vec![10; CV_W * CV_H]);
        assert_eq!(region_changed(&before, &other_window, acted, 4), None);
        let other_bounds = frame(1, (100, 0, 960, 540), vec![10; CV_W * CV_H]);
        assert_eq!(region_changed(&before, &other_bounds, acted, 4), None);
    }

    fn snap_with(nodes: Vec<UiNode>, rect: Rect) -> UiSnapshot {
        let mut snap = UiSnapshot::default();
        snap.window = WindowInfo {
            hwnd: 7,
            title: "Demo".into(),
            process_name: "Demo".into(),
            rect,
            ..Default::default()
        };
        snap.nodes = nodes;
        snap
    }

    fn node(role: &str, name: &str, rect: Rect) -> UiNode {
        UiNode {
            role: role.into(),
            name: name.into(),
            rect,
            is_enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn expected_text_and_action_rect_helpers() {
        let mut snap = UiSnapshot::default();
        let mut field = node("textfield", "Message", Rect { left: 10, top: 20, right: 210, bottom: 50 });
        field.value = Some("hello world".into());
        field.has_focus = true;
        snap.nodes.push(field);
        assert!(expected_text_present(&snap, "hello world"));
        assert!(expected_text_present(&snap, "HELLO"));
        assert!(!expected_text_present(&snap, "goodbye"));
        assert!(!expected_text_present(&snap, "  "));
        assert_eq!(
            action_rect(&json!({"name": "Message"}), Some(&snap)),
            Some(Rect { left: 10, top: 20, right: 210, bottom: 50 })
        );
        assert_eq!(
            action_rect(&json!({"x": 100, "y": 200}), Some(&snap)),
            Some(Rect { left: 84, top: 184, right: 116, bottom: 216 })
        );
        let drag = action_rect(&json!({"from_x": 10, "from_y": 20, "to_x": 110, "to_y": 220}), None).unwrap();
        assert_eq!((drag.left, drag.top, drag.right, drag.bottom), (2, 12, 118, 228));
    }

    #[test]
    fn classify_effect_prefers_local_evidence_and_returns_ambiguous_when_unclear() {
        let mut before = UiSnapshot::default();
        before.nodes.push(node("textfield", "Draft", Rect { left: 0, top: 0, right: 100, bottom: 30 }));
        let mut after = before.clone();
        after.nodes[0].value = Some("typed text".into());
        let typed = json!({"text": "typed text"});
        assert!(classify_effect("type_text", &typed, Some(&before), Some(&after), None, false, false, false).is_confirmed());
        let missing = json!({"text": "not there"});
        assert_eq!(
            classify_effect("type_text", &missing, Some(&before), Some(&after), Some(false), false, false, false),
            EffectVerdict::Unchanged("expected text missing from DOM and acted region unchanged".into())
        );
        assert_eq!(
            classify_effect("type_text", &missing, Some(&before), Some(&after), None, false, false, false),
            EffectVerdict::Ambiguous
        );
        assert!(classify_effect("window_control", &json!({}), None, None, None, false, false, true).is_confirmed());
        assert_eq!(
            classify_effect("click", &json!({}), None, None, Some(true), false, false, false),
            EffectVerdict::Confirmed("acted region pixels changed".into())
        );
        assert_eq!(
            classify_effect("click", &json!({}), None, None, Some(false), false, false, false),
            EffectVerdict::Unchanged("acted region pixels unchanged".into())
        );
        assert!(classify_effect("click", &json!({}), None, None, None, true, false, false).is_confirmed());
        assert_eq!(classify_effect("click", &json!({}), None, None, None, false, false, false), EffectVerdict::Ambiguous);
    }

    #[test]
    fn drag_preflight_rejects_out_of_bounds_and_non_draggable_targets() {
        let bounds = Rect { left: 100, top: 100, right: 900, bottom: 700 };
        let snap = snap_with(
            vec![
                node("btn", "Submit", Rect { left: 150, top: 150, right: 250, bottom: 190 }),
                node("slider", "Seek", Rect { left: 300, top: 500, right: 700, bottom: 520 }),
                node("img", "Cover", Rect { left: 400, top: 200, right: 520, bottom: 320 }),
            ],
            bounds,
        );
        let drag = |from, to, relative, canvas_app| DragPreflight { from, to, relative, canvas_app };

        // Inside the bounds and on a draggable image/slider/text area.
        assert!(drag_preflight(&drag((450, 250), (600, 250), false, false), Some(&snap), Some(bounds)).is_ok());
        assert!(drag_preflight(&drag((350, 510), (650, 510), false, false), Some(&snap), Some(bounds)).is_ok());
        assert!(drag_preflight(&drag((700, 400), (800, 400), false, false), Some(&snap), Some(bounds)).is_ok());

        // Start on a button -> clear actionable "not draggable" error.
        let err = drag_preflight(&drag((200, 170), (500, 170), false, false), Some(&snap), Some(bounds)).unwrap_err();
        assert!(matches!(err, DragIssue::NotDraggable { .. }));
        let msg = err.to_string();
        assert!(msg.contains("drag target not draggable — use click/scroll"), "{msg}");
        assert!(msg.contains("Submit"), "{msg}");

        // Out-of-bounds endpoints are rejected before posting any input.
        let err = drag_preflight(&drag((10, 170), (500, 170), false, false), Some(&snap), Some(bounds)).unwrap_err();
        assert!(matches!(err, DragIssue::StartOutside { .. }));
        assert!(err.to_string().contains("outside the active window"));
        let err = drag_preflight(&drag((450, 250), (1000, 250), false, false), Some(&snap), Some(bounds)).unwrap_err();
        assert!(matches!(err, DragIssue::EndOutside { .. }));
        // Relative/3D drags may leave the window bounds but still need a valid start.
        assert!(drag_preflight(&drag((450, 250), (1200, 250), true, false), Some(&snap), Some(bounds)).is_ok());
        assert!(drag_preflight(&drag((10, 250), (200, 250), true, false), Some(&snap), Some(bounds)).is_err());
        // Canvas apps can drag from any control (e.g. paint toolbar to canvas) without DOM complaints.
        assert!(drag_preflight(&drag((200, 170), (500, 170), false, true), Some(&snap), Some(bounds)).is_ok());
        // Zero-distance drags are refused.
        assert_eq!(
            drag_preflight(&drag((450, 250), (450, 250), false, false), Some(&snap), Some(bounds)),
            Err(DragIssue::EmptyDrag)
        );
        // Protected fields are reported separately.
        let mut protected = snap.clone();
        protected.nodes.push(UiNode {
            role: "textfield".into(),
            name: "Password".into(),
            rect: Rect { left: 600, top: 100, right: 800, bottom: 130 },
            is_enabled: true,
            is_protected: true,
            ..Default::default()
        });
        let err = drag_preflight(&drag((700, 115), (800, 115), false, false), Some(&protected), Some(bounds)).unwrap_err();
        assert!(matches!(err, DragIssue::ProtectedStart { .. }));
        // Retry budget: initial attempt + one automatic retry, capped.
        assert!(should_retry_drag(0));
        assert!(!should_retry_drag(1));
        assert!(!should_retry_drag(2));
        assert_eq!(MAX_DRAG_ATTEMPTS, 2);
    }
}
