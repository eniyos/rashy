//! Dive 3 Phase 2 adaptive change-driven settle detector.
//! Replaces static post-action sleeps with meaningful UIA delta checks that ignore
//! periodic ticking clocks, playback counters, and blinking cursors.

use rashy_uia::{UiNode, UiSnapshot};

/// Returns true when a UIA text/name value is purely a ticking clock or media timestamp
/// (e.g. `12:34`, `12:34:56`, `1:05 PM`, `04:19 / 12:00`), so settle watchers ignore it.
pub fn is_clock_like_text(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() || t.len() > 24 {
        return false;
    }
    let stripped = t
        .to_ascii_lowercase()
        .replace("am", "")
        .replace("pm", "")
        .replace('/', " ")
        .replace('-', " ");
    let parts: Vec<&str> = stripped.split_whitespace().collect();
    if parts.is_empty() {
        return false;
    }
    let mut saw_colon = false;
    for part in parts {
        if !part.contains(':') {
            return false;
        }
        saw_colon = true;
        let segs: Vec<&str> = part.split(':').collect();
        if !(2..=3).contains(&segs.len()) {
            return false;
        }
        if segs
            .iter()
            .any(|seg| seg.is_empty() || seg.len() > 2 || !seg.chars().all(|c| c.is_ascii_digit()))
        {
            return false;
        }
    }
    saw_colon
}

fn node_signature(n: &UiNode) -> Option<String> {
    let val = if n.is_protected {
        "[P]"
    } else {
        n.value.as_deref().unwrap_or("")
    };
    if !n.is_interactive() && is_clock_like_text(&n.name) && (val.is_empty() || is_clock_like_text(val)) {
        return None;
    }
    let filtered_val = if is_clock_like_text(val) { "" } else { val };
    Some(format!(
        "{}|{}|{}|{}|{}",
        n.role,
        n.name.trim(),
        filtered_val.trim(),
        n.state.as_deref().unwrap_or(""),
        n.has_focus as u8
    ))
}

/// Returns true when `curr` differs meaningfully from `prev` (window switch, added/removed
/// interactive controls, focus/state/value changes — ignoring pure ticking clock updates).
pub fn has_meaningful_ui_change(prev: &UiSnapshot, curr: &UiSnapshot) -> bool {
    if prev.window.hwnd != curr.window.hwnd || prev.window.title != curr.window.title {
        return true;
    }
    let prev_sigs: Vec<String> = prev.nodes.iter().filter_map(node_signature).collect();
    let curr_sigs: Vec<String> = curr.nodes.iter().filter_map(node_signature).collect();
    prev_sigs != curr_sigs
}

/// Builds the DOM section for a model turn. When a previous snapshot exists in the same
/// window and the diff is small, send only the changed-element lines (with the window
/// header) instead of the full compact tree; otherwise send the full tree.
/// Returns `(text, was_diff)`.
pub fn dom_prompt_for_turn(snap: &UiSnapshot, prev: Option<&UiSnapshot>) -> (String, bool) {
    let full = snap.to_compact_prompt(90);
    if let Some(prev) = prev {
        if prev.window.hwnd == snap.window.hwnd
            && snap.nodes.len() >= 16
            && prev.nodes.len() >= 16
            && snap.nodes.len().abs_diff(prev.nodes.len()) <= 8
        {
            if let Some(diff) = snap.diff_from(prev) {
                let line_count = diff.lines().count();
                if line_count <= 10 && diff.len() <= 900 {
                    let r = snap.window.rect;
                    let header = format!(
                        "[DOM DIFF since last turn — only changed elements; reuse earlier IDs if still valid]\nWIN: \"{}\" ({}) [{},{}..{},{}]\n",
                        snap.window.title,
                        snap.window.process_name,
                        r.left,
                        r.top,
                        r.right,
                        r.bottom
                    );
                    let body = format!("{header}{diff}\n");
                    if body.len() < full.len() {
                        return (body, true);
                    }
                }
            }
        }
    }
    (full, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rashy_uia::{UiAction, WindowInfo};

    #[test]
    fn clock_filter_ignores_timestamps_and_keeps_real_text() {
        for clk in ["12:34", "12:34:56", "1:05 PM", "04:19 / 12:00", "00:01"] {
            assert!(is_clock_like_text(clk), "expected clock: {clk}");
        }
        for real in ["Save", "Meeting at 3:00", "213x62", "Display is 42", "Error 404"] {
            assert!(!is_clock_like_text(real), "unexpected clock: {real}");
        }
    }

    #[test]
    fn meaningful_ui_change_ignores_clock_ticks_but_detects_real_updates() {
        let base = UiSnapshot {
            window: WindowInfo {
                hwnd: 1,
                title: "Player".into(),
                ..Default::default()
            },
            nodes: vec![
                UiNode {
                    id: "e1".into(),
                    role: "text".into(),
                    name: "01:23".into(),
                    ..Default::default()
                },
                UiNode {
                    id: "e2".into(),
                    role: "btn".into(),
                    name: "Pause".into(),
                    actions: vec![UiAction::Invoke],
                    is_enabled: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let mut clock_tick = base.clone();
        clock_tick.nodes[0].name = "01:24".into();
        assert!(!has_meaningful_ui_change(&base, &clock_tick));

        let mut real_change = base.clone();
        real_change.nodes[1].name = "Play".into();
        assert!(has_meaningful_ui_change(&base, &real_change));
    }
}

#[test]
fn dom_prompt_sends_small_diffs_and_full_tree_for_large_or_new_windows() {
    use rashy_uia::{Rect, UiNode, WindowInfo};
    let make_snap = |hwnd: isize, title: &str, count: usize| {
        let mut snap = UiSnapshot::default();
        snap.window = WindowInfo {
            hwnd,
            title: title.into(),
            process_name: "Safari".into(),
            rect: Rect { left: 0, top: 25, right: 1400, bottom: 900 },
            ..Default::default()
        };
        for i in 0..count {
            snap.nodes.push(UiNode {
                id: format!("e{i}"),
                role: "btn".into(),
                name: format!("Action {i}"),
                rect: Rect { left: 10, top: 10 + i as i32 * 24, right: 120, bottom: 30 + i as i32 * 24 },
                is_enabled: true,
                ..Default::default()
            });
        }
        snap
    };
    let prev = make_snap(7, "YouTube", 24);
    // First observation (no previous snapshot) -> full tree.
    let (text, is_diff) = dom_prompt_for_turn(&prev, None);
    assert!(!is_diff);
    assert!(text.contains("WIN: \"YouTube\""));
    assert!(text.contains("Action 23"));

    // Small single-node change -> compact diff, shorter than the full tree.
    let mut small = prev.clone();
    small.nodes.push(UiNode {
        id: "e99".into(),
        role: "btn".into(),
        name: "Pause".into(),
        rect: Rect { left: 10, top: 700, right: 100, bottom: 724 },
        is_enabled: true,
        ..Default::default()
    });
    let (diff_text, is_diff) = dom_prompt_for_turn(&small, Some(&prev));
    assert!(is_diff, "small change should send a DOM diff: {diff_text}");
    assert!(diff_text.contains("DOM DIFF"));
    assert!(diff_text.contains("+ e99 btn \"Pause\""), "{diff_text}");
    let (full_text, _) = dom_prompt_for_turn(&small, None);
    assert!(diff_text.len() < full_text.len());

    // Large change (many added elements) -> full tree.
    let mut large = prev.clone();
    for i in 0..18 {
        large.nodes.push(UiNode {
            id: format!("n{i}"),
            role: "btn".into(),
            name: format!("New {i}"),
            rect: Rect { left: 10, top: 400 + i, right: 80, bottom: 420 + i },
            is_enabled: true,
            ..Default::default()
        });
    }
    let (large_text, is_diff) = dom_prompt_for_turn(&large, Some(&prev));
    assert!(!is_diff, "large change must send the full tree");
    assert!(large_text.contains("Action 23"));

    // Different window -> full tree.
    let other = make_snap(8, "Notes", 24);
    let (other_text, is_diff) = dom_prompt_for_turn(&other, Some(&prev));
    assert!(!is_diff);
    assert!(other_text.contains("WIN: \"Notes\""));
}
