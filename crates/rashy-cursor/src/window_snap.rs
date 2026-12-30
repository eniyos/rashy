//! Pure window placement geometry shared by the macOS and Windows window managers.
//! All rectangles are global screen points in `(left, top, right, bottom)` form.
//! Placement targets are computed from the display's *visible* frame (the area left by
//! the menu bar, Dock or taskbar) so snapped windows never cover system chrome.

/// Gap kept between snapped windows and the visible frame edges / each other.
pub const SNAP_GAP: i32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
}

impl Placement {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut s = raw
            .trim()
            .to_ascii_lowercase()
            .replace(['-', '_'], " ");
        loop {
            let before = s.clone();
            for suffix in [
                " of the screen",
                " of the display",
                " of the monitor",
                " of screen",
                " of display",
                " of monitor",
                " on the screen",
                " on screen",
                " corner",
                " side",
                " area",
            ] {
                if let Some(head) = s.strip_suffix(suffix) {
                    s = head.trim().to_string();
                }
            }
            if s == before {
                break;
            }
        }
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(match s.as_str() {
            "left" | "left half" | "left side" | "half left" => Self::LeftHalf,
            "right" | "right half" | "right side" | "half right" => Self::RightHalf,
            "top" | "top half" | "upper half" => Self::TopHalf,
            "bottom" | "bottom half" | "lower half" => Self::BottomHalf,
            "top left" | "left top" | "upper left" | "left upper" => Self::TopLeft,
            "top right" | "right top" | "upper right" | "right upper" => Self::TopRight,
            "bottom left" | "left bottom" | "lower left" | "left lower" => Self::BottomLeft,
            "bottom right" | "right bottom" | "lower right" | "right lower" => Self::BottomRight,
            "center" | "centre" | "middle" | "centre of the screen" => Self::Center,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::LeftHalf => "left-half",
            Self::RightHalf => "right-half",
            Self::TopHalf => "top-half",
            Self::BottomHalf => "bottom-half",
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
            Self::BottomLeft => "bottom-left",
            Self::BottomRight => "bottom-right",
            Self::Center => "center",
        }
    }
}

/// A screen-space rectangle `(left, top, right, bottom)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl SnapRect {
    pub fn from_ltrb(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right: right.max(left),
            bottom: bottom.max(top),
        }
    }

    pub fn from_xywh(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self::from_ltrb(left, top, left + width.max(0), top + height.max(0))
    }

    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn center(self) -> (i32, i32) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn as_tuple(self) -> (i32, i32, i32, i32) {
        (self.left, self.top, self.width(), self.height())
    }
}

fn inset(visible: (i32, i32, i32, i32), gap: i32) -> SnapRect {
    let (l, t, r, b) = visible;
    let r = r.max(l);
    let b = b.max(t);
    let max_gap_x = ((r - l) / 4).max(0);
    let max_gap_y = ((b - t) / 4).max(0);
    let gx = gap.max(0).min(max_gap_x);
    let gy = gap.max(0).min(max_gap_y);
    SnapRect::from_ltrb(l + gx, t + gy, r - gx, b - gy)
}

/// Target rectangle for a snapping placement inside the visible frame, leaving `gap`
/// between the window and the visible edges and between adjacent halves/corners.
pub fn target_rect(placement: Placement, visible: (i32, i32, i32, i32), gap: i32) -> SnapRect {
    let (l, t, r, b) = visible;
    let (r, b) = (r.max(l), b.max(t));
    let max_gap_x = ((r - l) / 6).max(0);
    let max_gap_y = ((b - t) / 6).max(0);
    let gx = gap.max(0).min(max_gap_x);
    let gy = gap.max(0).min(max_gap_y);
    let mid_x = l + (r - l) / 2;
    let mid_y = t + (b - t) / 2;
    let full = inset(visible, gap);
    match placement {
        Placement::LeftHalf => SnapRect::from_ltrb(l + gx, t + gy, mid_x - gx / 2, b - gy),
        Placement::RightHalf => SnapRect::from_ltrb(mid_x + gx / 2, t + gy, r - gx, b - gy),
        Placement::TopHalf => SnapRect::from_ltrb(l + gx, t + gy, r - gx, mid_y - gy / 2),
        Placement::BottomHalf => SnapRect::from_ltrb(l + gx, mid_y + gy / 2, r - gx, b - gy),
        Placement::TopLeft => {
            SnapRect::from_ltrb(l + gx, t + gy, mid_x - gx / 2, mid_y - gy / 2)
        }
        Placement::TopRight => {
            SnapRect::from_ltrb(mid_x + gx / 2, t + gy, r - gx, mid_y - gy / 2)
        }
        Placement::BottomLeft => {
            SnapRect::from_ltrb(l + gx, mid_y + gy / 2, mid_x - gx / 2, b - gy)
        }
        Placement::BottomRight => {
            SnapRect::from_ltrb(mid_x + gx / 2, mid_y + gy / 2, r - gx, b - gy)
        }
        Placement::Center => full,
    }
}

/// Maximized windows fill the usable frame exactly (no extra gap: it already excludes
/// the menu bar / Dock / taskbar).
pub fn maximize_rect(visible: (i32, i32, i32, i32)) -> SnapRect {
    let (l, t, r, b) = visible;
    SnapRect::from_ltrb(l, t, r.max(l), b.max(t))
}

/// Centers the window at its current size inside the visible frame. Oversized windows are
/// clamped to the visible frame minus `gap` so the title bar and edges stay reachable.
pub fn center_rect(current: SnapRect, visible: (i32, i32, i32, i32), gap: i32) -> SnapRect {
    let max = inset(visible, gap);
    if max.width() <= 0 || max.height() <= 0 {
        return max;
    }
    let fallback_w = (max.width() as f32 * 0.65).round() as i32;
    let fallback_h = (max.height() as f32 * 0.75).round() as i32;
    let want_w = if current.width() > 0 { current.width() } else { fallback_w };
    let want_h = if current.height() > 0 { current.height() } else { fallback_h };
    let w = want_w.clamp(1, max.width());
    let h = want_h.clamp(1, max.height());
    let left = max.left + (max.width() - w) / 2;
    let top = max.top + (max.height() - h) / 2;
    SnapRect::from_ltrb(left, top, left + w, top + h)
}

/// Moves a window to another display's visible frame, preserving its size (clamped to the
/// target) and its relative horizontal/vertical position within the source visible frame.
pub fn move_to_display_rect(
    current: SnapRect,
    current_visible: (i32, i32, i32, i32),
    target_visible: (i32, i32, i32, i32),
    gap: i32,
) -> SnapRect {
    let target = inset(target_visible, gap);
    if target.width() <= 0 || target.height() <= 0 {
        return target;
    }
    let old = SnapRect::from_ltrb(
        current_visible.0,
        current_visible.1,
        current_visible.2.max(current_visible.0),
        current_visible.3.max(current_visible.1),
    );
    let w = current.width().max(1).min(target.width());
    let h = current.height().max(1).min(target.height());
    let rel_x = if old.width() > current.width() && current.width() > 0 {
        ((current.left - old.left) as f32 / (old.width() - current.width()) as f32).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let rel_y = if old.height() > current.height() && current.height() > 0 {
        ((current.top - old.top) as f32 / (old.height() - current.height()) as f32).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let left = target.left + (rel_x * (target.width() - w) as f32).round() as i32;
    let top = target.top + (rel_y * (target.height() - h) as f32).round() as i32;
    SnapRect::from_ltrb(left, top, left + w, top + h)
}

/// Index of the next display in left-to-right order, clamped at the ends (no wrap).
pub fn adjacent_display(current: usize, count: usize, forward: bool) -> Option<usize> {
    if count < 2 || current >= count {
        return None;
    }
    if forward {
        (current + 1 < count).then_some(current + 1)
    } else {
        current.checked_sub(1)
    }
}

/// Index of the display nearest to a point (distance to its rectangle, 0 if inside).
pub fn nearest_display_index(displays: &[(i32, i32, i32, i32)], x: i32, y: i32) -> Option<usize> {
    displays
        .iter()
        .enumerate()
        .min_by_key(|(_, b)| {
            let (l, t, r, bottom) = **b;
            let dx = (l - x).max(x - (r - 1)).max(0) as i64;
            let dy = (t - y).max(y - (bottom - 1)).max(0) as i64;
            dx * dx + dy * dy
        })
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VISIBLE: (i32, i32, i32, i32) = (0, 25, 1512, 957); // 1512x932 after menu bar + Dock
    const GAP: i32 = 6;

    #[test]
    fn parses_placement_names_including_separators_and_synonyms() {
        for (raw, want) in [
            ("left", Placement::LeftHalf),
            ("left half", Placement::LeftHalf),
            ("left-half", Placement::LeftHalf),
            ("right side", Placement::RightHalf),
            ("top half", Placement::TopHalf),
            ("bottom", Placement::BottomHalf),
            ("bottom-left", Placement::BottomLeft),
            ("bottom left corner", Placement::BottomLeft),
            ("upper right", Placement::TopRight),
            ("lower left", Placement::BottomLeft),
            ("bottom-right", Placement::BottomRight),
            ("centre", Placement::Center),
            ("center of the screen", Placement::Center),
        ] {
            assert_eq!(Placement::parse(raw), Some(want), "{raw}");
        }
        assert_eq!(Placement::parse("diagonal"), None);
        assert_eq!(Placement::parse(""), None);
    }

    #[test]
    fn halves_and_corners_stay_inside_the_visible_frame() {
        for p in [
            Placement::LeftHalf,
            Placement::RightHalf,
            Placement::TopHalf,
            Placement::BottomHalf,
            Placement::TopLeft,
            Placement::TopRight,
            Placement::BottomLeft,
            Placement::BottomRight,
            Placement::Center,
        ] {
            let r = target_rect(p, VISIBLE, GAP);
            assert!(r.left >= VISIBLE.0 + GAP, "{p:?} {r:?}");
            assert!(r.top >= VISIBLE.1 + GAP, "{p:?} {r:?}");
            assert!(r.right <= VISIBLE.2 - GAP, "{p:?} {r:?}");
            assert!(r.bottom <= VISIBLE.3 - GAP, "{p:?} {r:?}");
            assert!(r.width() > 100 && r.height() > 100, "{p:?} {r:?}");
        }
        let mid_x = VISIBLE.0 + (VISIBLE.2 - VISIBLE.0) / 2;
        let mid_y = VISIBLE.1 + (VISIBLE.3 - VISIBLE.1) / 2;
        let left = target_rect(Placement::LeftHalf, VISIBLE, GAP);
        let right = target_rect(Placement::RightHalf, VISIBLE, GAP);
        assert_eq!(left.left, VISIBLE.0 + GAP);
        assert_eq!(left.right, mid_x - GAP / 2);
        assert_eq!(right.left, mid_x + GAP / 2);
        assert_eq!(right.right, VISIBLE.2 - GAP);
        assert!(left.right < right.left, "halves must not overlap");
        let tl = target_rect(Placement::TopLeft, VISIBLE, GAP);
        let br = target_rect(Placement::BottomRight, VISIBLE, GAP);
        assert_eq!(tl.top, VISIBLE.1 + GAP);
        assert_eq!(tl.right, mid_x - GAP / 2);
        assert_eq!(tl.bottom, mid_y - GAP / 2);
        assert_eq!(br.left, mid_x + GAP / 2);
        assert_eq!(br.top, mid_y + GAP / 2);
        assert_eq!(br.right, VISIBLE.2 - GAP);
        assert_eq!(br.bottom, VISIBLE.3 - GAP);
        let top = target_rect(Placement::TopHalf, VISIBLE, GAP);
        let bottom = target_rect(Placement::BottomHalf, VISIBLE, GAP);
        assert!(top.bottom < bottom.top);
        assert_eq!(top.width(), bottom.width());
    }

    #[test]
    fn maximize_fills_visible_frame_without_covering_dock_or_menu_bar() {
        let max = maximize_rect(VISIBLE);
        assert_eq!(max, SnapRect::from_ltrb(0, 25, 1512, 957));
        assert!(max.top >= 25 && max.bottom <= 957);
        // Degenerate displays never produce inverted rectangles.
        let tiny = target_rect(Placement::LeftHalf, (10, 10, 10, 10), 6);
        assert_eq!(tiny.width(), 0);
    }

    #[test]
    fn centers_at_current_size_and_clamps_oversized_windows() {
        let current = SnapRect::from_xywh(100, 100, 800, 600);
        let centered = center_rect(current, VISIBLE, GAP);
        assert_eq!(centered.width(), 800);
        assert_eq!(centered.height(), 600);
        let vis_center = (
            (VISIBLE.0 + VISIBLE.2) / 2,
            (VISIBLE.1 + VISIBLE.3) / 2,
        );
        let c = centered.center();
        assert!((c.0 - vis_center.0).abs() <= 1 && (c.1 - vis_center.1).abs() <= 1, "{c:?} vs {vis_center:?}");
        assert!(centered.left >= VISIBLE.0 + GAP && centered.right <= VISIBLE.2 - GAP);
        // Oversized window clamps into the visible frame.
        let huge = SnapRect::from_xywh(-500, -500, 4000, 3000);
        let clamped = center_rect(huge, VISIBLE, GAP);
        assert_eq!(clamped, inset(VISIBLE, GAP));
        // Zero-size current uses a reasonable default size (65% x 75% of visible).
        let fallback = center_rect(SnapRect::from_ltrb(0, 0, 0, 0), VISIBLE, GAP);
        assert!(fallback.width() > VISIBLE.0 && fallback.width() < VISIBLE.2);
        assert!(fallback.height() > VISIBLE.1 && fallback.height() < VISIBLE.3);
    }

    #[test]
    fn moving_to_another_display_preserves_size_and_clamps_on_target() {
        let left_visible = (0, 25, 1440, 900);
        let right_visible = (1440, 25, 2880, 860);
        let current = SnapRect::from_xywh(50, 100, 700, 500);
        let moved = move_to_display_rect(current, left_visible, right_visible, GAP);
        assert_eq!(moved.width(), 700);
        assert_eq!(moved.height(), 500);
        assert!(moved.left >= right_visible.0 + GAP && moved.right <= right_visible.2 - GAP);
        assert!(moved.top >= right_visible.1 + GAP && moved.bottom <= right_visible.3 - GAP);
        // Leftmost position on source maps near the left edge on target.
        let leftmost = SnapRect::from_xywh(0, 25, 600, 400);
        let mapped = move_to_display_rect(leftmost, left_visible, right_visible, GAP);
        assert_eq!(mapped.left, right_visible.0 + GAP);
        // Oversized source clamps to target visible area.
        let big = SnapRect::from_xywh(0, 0, 2000, 1500);
        let clamped = move_to_display_rect(big, left_visible, right_visible, GAP);
        assert_eq!(clamped, inset(right_visible, GAP));
    }

    #[test]
    fn adjacent_display_and_nearest_selection_are_clamped() {
        assert_eq!(adjacent_display(0, 2, true), Some(1));
        assert_eq!(adjacent_display(1, 2, true), None);
        assert_eq!(adjacent_display(1, 2, false), Some(0));
        assert_eq!(adjacent_display(0, 2, false), None);
        assert_eq!(adjacent_display(0, 1, true), None);
        let displays = [(0, 0, 1440, 900), (1440, 0, 2880, 900), (-1920, 0, 0, 1080)];
        assert_eq!(nearest_display_index(&displays, 100, 100), Some(0));
        assert_eq!(nearest_display_index(&displays, 2000, 500), Some(1));
        assert_eq!(nearest_display_index(&displays, -500, 500), Some(2));
        assert_eq!(nearest_display_index(&[], 0, 0), None);
    }
}
