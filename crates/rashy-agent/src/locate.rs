//! Tree-based `locate`: find a described control in the live accessibility tree.
//!
//! Text-only (no image recognition): matches element labels, help text, automation ids and
//! element ids in the current snapshot by exact phrase, phrase containment, ordinal phrases
//! ("the third star") and word overlap. The idea mirrors openSkydive's `locate` tool
//! (Apache-2.0, ThinkFlowLab) with a tree matcher instead of a local vision model: the answer
//! names an element id to click, and lists the other candidates when several match.

use crate::run_plan::strip_invisible;
use rashy_uia::{Rect, UiNode, UiSnapshot};
use serde_json::Value;

/// Most candidates listed in one answer.
pub const MAX_LISTED: usize = 8;
/// Lowest score `watch_and_click` accepts when resolving its target through the tree matcher.
pub const WATCH_MIN_SCORE: f32 = 450.0;

const STOP_WORDS: &[&str] = &[
    "the", "a", "an", "my", "this", "that", "of", "for", "to", "in", "on", "at", "with",
];
const ROLE_WORDS: &[&str] = &[
    "button", "btn", "link", "tab", "field", "box", "icon", "menu", "item", "checkbox", "switch",
    "entry", "input", "textbox", "control", "option", "row", "cell",
];

/// Lowercase, bidi marks stripped, whitespace collapsed.
pub fn normalize_label(text: &str) -> String {
    strip_invisible(text)
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn tokens(text: &str) -> Vec<String> {
    let cleaned = strip_invisible(text).to_ascii_lowercase();
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in cleaned.chars() {
        if c.is_alphanumeric()
            || matches!(c, '+' | '-' | '×' | '÷' | '*' | '/' | '=' | '&' | '%' | '#' | '@' | '!' | '?')
        {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out.into_iter()
        .filter(|t| !t.is_empty() && !STOP_WORDS.contains(&t.as_str()))
        .collect()
}

fn token_match(query: &str, label: &str) -> bool {
    if query == label {
        return true;
    }
    if query.chars().count() >= 3 && label.starts_with(query) {
        return true;
    }
    if label.chars().count() >= 3 && query.starts_with(label) {
        return true;
    }
    false
}

fn coverage(q_tokens: &[String], label: &str) -> f32 {
    if q_tokens.is_empty() {
        return 0.0;
    }
    let l_tokens = tokens(label);
    let overlap = q_tokens
        .iter()
        .filter(|q| l_tokens.iter().any(|l| token_match(q, l)))
        .count();
    overlap as f32 / q_tokens.len() as f32
}

/// Drop leading stop words and trailing role nouns: "Next button" -> "next", "the + button" -> "+".
pub fn strip_role_words(query: &str) -> String {
    let mut words: Vec<&str> = query.split_whitespace().collect();
    while words.first().is_some_and(|w| STOP_WORDS.contains(w)) {
        words.remove(0);
    }
    while let Some(last) = words.last() {
        if ROLE_WORDS.contains(last) || STOP_WORDS.contains(last) {
            words.pop();
        } else {
            break;
        }
    }
    if words.is_empty() {
        query.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        words.join(" ")
    }
}

fn ordinal_number(word: &str) -> Option<usize> {
    match word {
        "first" | "1st" | "1" => Some(1),
        "second" | "2nd" | "2" => Some(2),
        "third" | "3rd" | "3" => Some(3),
        "fourth" | "4th" | "4" => Some(4),
        "fifth" | "5th" | "5" => Some(5),
        "sixth" | "6th" | "6" => Some(6),
        "seventh" | "7th" | "7" => Some(7),
        "eighth" | "8th" | "8" => Some(8),
        "ninth" | "9th" | "9" => Some(9),
        "tenth" | "10th" | "10" => Some(10),
        _ => None,
    }
}

fn ordinal_word(n: usize) -> Option<&'static str> {
    match n {
        1 => Some("first"),
        2 => Some("second"),
        3 => Some("third"),
        4 => Some("fourth"),
        5 => Some("fifth"),
        6 => Some("sixth"),
        7 => Some("seventh"),
        8 => Some("eighth"),
        9 => Some("ninth"),
        10 => Some("tenth"),
        _ => None,
    }
}

fn parse_ordinal(q_tokens: &[String]) -> Option<(usize, Vec<String>)> {
    let first = q_tokens.first()?;
    let n = ordinal_number(first)?;
    let rest: Vec<String> = q_tokens[1..]
        .iter()
        .filter(|t| !ROLE_WORDS.contains(&t.as_str()))
        .cloned()
        .collect();
    if rest.is_empty() {
        None
    } else {
        Some((n, rest))
    }
}

fn label_has_number(label: &str, n: usize) -> bool {
    let runs = label
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<usize>().ok());
    if runs.into_iter().any(|v| v == n) {
        return true;
    }
    let words: Vec<String> = tokens(label);
    let nth = n.to_string();
    let ord = ordinal_word(n).unwrap_or("");
    words
        .iter()
        .any(|w| *w == nth || *w == ord || *w == format!("{n}th") || *w == format!("{n}st") || *w == format!("{n}nd") || *w == format!("{n}rd"))
}

fn node_labels(node: &UiNode) -> Vec<String> {
    let mut labels = Vec::new();
    let name = normalize_label(&node.name);
    if !name.is_empty() {
        labels.push(name);
    }
    if let Some(help) = node.help.as_deref() {
        let h = normalize_label(help);
        if !h.is_empty() && !labels.contains(&h) {
            labels.push(h);
        }
    }
    labels
}

fn node_display_name(node: &UiNode) -> String {
    let name = node.name.trim();
    if !name.is_empty() {
        return name.to_string();
    }
    if let Some(help) = node.help.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
        return help.to_string();
    }
    if !node.automation_id.trim().is_empty() {
        return node.automation_id.trim().to_string();
    }
    node.id.clone()
}

/// The label other tools show for a node: name, else help text, else automation id, else id.
pub fn node_display_name_pub(node: &UiNode) -> String {
    node_display_name(node)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchKind {
    Exact,
    Ordinal,
    Contains,
    Words,
    None,
}

impl MatchKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Exact => "exact label/id",
            Self::Ordinal => "ordinal match",
            Self::Contains => "label contains",
            Self::Words => "word overlap",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LocateHit {
    pub id: String,
    pub role: String,
    pub name: String,
    pub help: Option<String>,
    pub rect: Rect,
    pub center: (i32, i32),
    pub score: f32,
    pub kind: MatchKind,
    pub enabled: bool,
    pub interactive: bool,
    pub index: usize,
}

impl LocateHit {
    pub fn describe(&self) -> String {
        let mut s = format!("{} {} \"{}\"", self.id, self.role, self.name);
        if let Some(help) = &self.help {
            if !help.trim().is_empty() && !help.eq_ignore_ascii_case(&self.name) {
                s.push_str(&format!(" (help \"{}\")", help.trim()));
            }
        }
        s.push_str(&format!(" at center ({},{})", self.center.0, self.center.1));
        if !self.enabled {
            s.push_str(" [disabled]");
        }
        s
    }
}

#[derive(Debug, Clone)]
pub struct LocateReport {
    pub description: String,
    pub window_title: String,
    pub kind: MatchKind,
    /// All matches sorted best first; tied best-score hits come first in tree order.
    pub hits: Vec<LocateHit>,
    pub ambiguous: bool,
    pub best_score: f32,
    pub ordinal_note: Option<String>,
    pub named_nodes: usize,
}

impl LocateReport {
    pub fn best(&self) -> Option<&LocateHit> {
        self.hits.first()
    }

    pub fn to_model_text(&self) -> String {
        let title = if self.window_title.trim().is_empty() {
            "the current window".to_string()
        } else {
            format!("\"{}\"", self.window_title.trim())
        };
        if self.hits.is_empty() {
            return format!(
                "locate: no control in {title} matches \"{}\". Text-only match over the accessibility tree (element names, help text and ids) — it cannot see unlabeled icons, canvas items or pictures; take a screenshot and click by coordinates if the target has no label. Nothing was clicked.",
                self.description
            );
        }
        let best = &self.hits[0];
        if self.ambiguous {
            let tied: Vec<&LocateHit> = self
                .hits
                .iter()
                .filter(|h| (h.score - self.best_score).abs() < 0.01)
                .take(MAX_LISTED)
                .collect();
            let mut out = format!(
                "locate: ambiguous — {} controls in {title} match \"{}\" equally ({}):",
                tied.len(),
                self.description,
                best.kind.label()
            );
            for hit in &tied {
                out.push_str(&format!("\n- {}", hit.describe()));
            }
            out.push_str(
                "\nClick the intended element id with {\"tool\":\"click\",\"args\":{\"id\":\"...\"}} or describe it more precisely. Nothing was clicked.",
            );
            return out;
        }
        let mut out = format!(
            "locate: \"{}\" → {} in {title} (matched by {}, score {:.0}).",
            self.description,
            best.describe(),
            best.kind.label(),
            best.score
        );
        if let Some(note) = &self.ordinal_note {
            out.push(' ');
            out.push_str(note.trim_end_matches('.'));
            out.push('.');
        }
        out.push_str(&format!(
            " Click it with {{\"tool\":\"click\",\"args\":{{\"id\":\"{}\"}}}}.",
            best.id
        ));
        let others: Vec<String> = self
            .hits
            .iter()
            .skip(1)
            .filter(|h| h.score >= 0.75 * self.best_score)
            .take(3)
            .map(LocateHit::describe)
            .collect();
        if !others.is_empty() {
            out.push_str(" Other possible matches: ");
            out.push_str(&others.join("; "));
            out.push('.');
        }
        out
    }
}

fn hit_from(node: &UiNode, index: usize, score: f32, kind: MatchKind) -> LocateHit {
    LocateHit {
        id: node.id.clone(),
        role: node.role.clone(),
        name: node_display_name(node),
        help: node.help.clone(),
        rect: node.rect,
        center: node.center(),
        score,
        kind,
        enabled: node.is_enabled,
        interactive: node.is_interactive(),
        index,
    }
}

fn score_node(node: &UiNode, query: &str, stripped: &str, q_tokens: &[String]) -> Option<(f32, MatchKind)> {
    let mut best: Option<(f32, MatchKind)> = None;
    let mut consider = |score: f32, kind: MatchKind| {
        if best.map_or(true, |(s, _)| score > s) {
            best = Some((score, kind));
        }
    };
    let id_norm = normalize_label(&node.id);
    let auto_norm = normalize_label(&node.automation_id);
    if (!id_norm.is_empty() && id_norm == query) || (!auto_norm.is_empty() && auto_norm == query) {
        consider(1000.0, MatchKind::Exact);
    }
    for label in node_labels(node) {
        if label == query || label == stripped {
            consider(1000.0, MatchKind::Exact);
        } else if stripped.chars().count() >= 2 && label.contains(stripped) {
            consider(800.0, MatchKind::Contains);
        } else if label.chars().count() >= 3 && stripped.contains(&label) {
            consider(700.0, MatchKind::Contains);
        } else {
            let cov = coverage(q_tokens, &label);
            if cov >= 0.999 {
                consider(500.0, MatchKind::Words);
            } else if cov >= 0.5 {
                consider(200.0 + 200.0 * cov, MatchKind::Words);
            }
        }
    }
    best
}

fn hit_rank(hit: &LocateHit) -> i32 {
    (hit.enabled as i32) * 2 + (hit.interactive as i32) * 2 + (!hit.rect.is_empty() as i32)
}

/// Ranks the snapshot's controls against a description and reports the best match plus ambiguity.
pub fn match_snapshot(snap: &UiSnapshot, description: &str) -> LocateReport {
    let query = normalize_label(description);
    let stripped = strip_role_words(&query);
    let q_tokens = tokens(&stripped);
    let named_nodes = snap
        .nodes
        .iter()
        .filter(|n| !node_labels(n).is_empty() || !normalize_label(&n.id).is_empty())
        .count();

    let mut hits: Vec<LocateHit> = Vec::new();
    let mut ordinal_note: Option<String> = None;
    let mut kind = MatchKind::None;

    if let Some((n, noun)) = parse_ordinal(&q_tokens) {
        let nominal: Vec<&UiNode> = snap
            .nodes
            .iter()
            .filter(|node| {
                node_labels(node)
                    .iter()
                    .any(|label| coverage(&noun, label) >= 0.999)
            })
            .collect();
        if !nominal.is_empty() {
            let numbered: Vec<&UiNode> = nominal
                .iter()
                .copied()
                .filter(|node| {
                    node_labels(node)
                        .iter()
                        .any(|label| label_has_number(label, n))
                })
                .collect();
            if !numbered.is_empty() {
                for node in &numbered {
                    let index = snap.nodes.iter().position(|x| std::ptr::eq(x, *node)).unwrap_or(0);
                    hits.push(hit_from(node, index, 960.0, MatchKind::Ordinal));
                }
                ordinal_note = Some(format!(
                    "Matched the {} match by its number in the label.",
                    ordinal_word(n).unwrap_or("nth")
                ));
            } else if nominal.len() >= n {
                let node = nominal[n - 1];
                let index = snap.nodes.iter().position(|x| std::ptr::eq(x, node)).unwrap_or(0);
                hits.push(hit_from(node, index, 900.0, MatchKind::Ordinal));
                ordinal_note = Some(format!(
                    "Took the {} matching control in tree order: its label has no number.",
                    ordinal_word(n).unwrap_or("nth")
                ));
            }
            if !hits.is_empty() {
                kind = MatchKind::Ordinal;
            }
        }
    }

    if hits.is_empty() {
        for (index, node) in snap.nodes.iter().enumerate() {
            if let Some((score, matched)) = score_node(node, &query, &stripped, &q_tokens) {
                hits.push(hit_from(node, index, score, matched));
            }
        }
    }

    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| hit_rank(b).cmp(&hit_rank(a)))
            .then_with(|| a.index.cmp(&b.index))
    });

    let best_score = hits.first().map(|h| h.score).unwrap_or(0.0);
    let tied = hits
        .iter()
        .filter(|h| (h.score - best_score).abs() < 0.01)
        .count();
    if hits.first().is_some() && kind == MatchKind::None {
        kind = hits[0].kind;
    }
    let ambiguous = tied > 1;
    LocateReport {
        description: description.trim().to_string(),
        window_title: snap.window.title.clone(),
        kind,
        hits,
        ambiguous,
        best_score,
        ordinal_note,
        named_nodes,
    }
}

/// The `locate` tool's answer for one call: pure tree matching, no desktop input.
pub fn locate_tool_text(args: &Value, snap: Option<&UiSnapshot>) -> String {
    let description = args
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if description.is_empty() {
        return "locate: needs a non-empty \"description\" (what to find, e.g. \"the third star\" or \"Next button\"). Nothing was searched or clicked.".into();
    }
    let Some(snap) = snap else {
        return "locate: no window tree is available yet; read the window first (inspect {}) and try again. Nothing was clicked.".into();
    };
    if snap.is_excluded_window {
        return "locate: the current window is excluded by privacy settings, so its tree was not read. Nothing was clicked.".into();
    }
    if let Some(app) = args
        .get("app")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !crate::run_plan::app_matches(app, snap) {
            return format!(
                "locate: the current window is \"{}\" ({}), not \"{}\"; switch to that window or omit app. Nothing was clicked.",
                snap.window.title, snap.window.process_name, app
            );
        }
    }
    match_snapshot(snap, description).to_model_text()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rashy_uia::WindowInfo;

    fn node(id: &str, role: &str, name: &str, left: i32, top: i32) -> UiNode {
        UiNode {
            id: id.into(),
            role: role.into(),
            name: name.into(),
            rect: Rect { left, top, right: left + 80, bottom: top + 30 },
            is_enabled: true,
            ..Default::default()
        }
    }

    fn snap(nodes: Vec<UiNode>) -> UiSnapshot {
        UiSnapshot {
            window: WindowInfo {
                hwnd: 7,
                title: "Counter".into(),
                process_name: "Browser".into(),
                rect: Rect { left: 0, top: 0, right: 800, bottom: 600 },
                ..Default::default()
            },
            nodes,
            ..Default::default()
        }
    }

    fn text_tool(args: Value) -> String {
        locate_tool_text(&args, Some(&snap(vec![node("e1", "btn", "Next", 100, 100)])))
    }

    #[test]
    fn exact_and_id_and_role_word_matches_rank_first() {
        let s = snap(vec![
            node("e1", "btn", "Next", 100, 100),
            node("e2", "btn", "Next page", 200, 100),
            node("e3", "btn", "Back", 300, 100),
        ]);
        let r = match_snapshot(&s, "Next button");
        assert_eq!(r.kind, MatchKind::Exact);
        assert_eq!(r.best().unwrap().id, "e1");
        assert_eq!(r.best().unwrap().center, (140, 115));
        assert!(!r.ambiguous);

        // "Next" is an exact match; "Next page" contains it and ranks lower.
        let r = match_snapshot(&s, "Next");
        assert_eq!(r.best().unwrap().id, "e1");
        assert_eq!(r.best().unwrap().score, 1000.0);
        let same = r.hits.iter().filter(|h| h.id == "e2").next().unwrap();
        assert_eq!(same.score, 800.0);
        assert_eq!(same.kind, MatchKind::Contains);

        // Element id resolves directly.
        let r = match_snapshot(&s, "e3");
        assert_eq!(r.best().unwrap().id, "e3");
        assert_eq!(r.kind, MatchKind::Exact);

        // Text answer names the id, center and the click call.
        let text = r.to_model_text();
        assert!(text.contains("e3 btn \"Back\"") && text.contains("(340,115)"), "{text}");
        assert!(text.contains("\"id\":\"e3\""), "{text}");
    }

    #[test]
    fn word_overlap_and_help_text_find_controls_but_partial_matches_rank_lower() {
        let mut gear = node("e4", "btn", "", 400, 100);
        gear.help = Some("Settings".into());
        let s = snap(vec![
            node("e1", "edit", "Search", 100, 200),
            node("e2", "btn", "Delete selected row", 100, 250),
            gear,
            node("e5", "btn", "Save", 100, 300),
            node("e6", "btn", "Save as", 200, 300),
        ]);
        assert_eq!(match_snapshot(&s, "search box").best().unwrap().id, "e1");
        let r = match_snapshot(&s, "delete row");
        assert_eq!(r.best().unwrap().id, "e2");
        assert!(r.best().unwrap().score >= 450.0);
        // Every word present but not as a phrase: word-overlap tier.
        let r = match_snapshot(&s, "selected delete");
        assert_eq!(r.best().unwrap().id, "e2");
        assert_eq!(r.kind, MatchKind::Words);
        assert!(r.best().unwrap().score >= 450.0);
        let r = match_snapshot(&s, "settings");
        assert_eq!(r.best().unwrap().id, "e4");
        assert!(r.to_model_text().contains("e4 btn \"Settings\""), "{}", r.to_model_text());
        // "save" is exact for Save and ranks above "Save as" (contains only).
        let r = match_snapshot(&s, "save");
        assert_eq!(r.best().unwrap().id, "e5");
        assert!(!r.ambiguous);
        let other = r.hits.iter().find(|h| h.id == "e6").unwrap();
        assert!(other.score < r.best_score);
    }

    #[test]
    fn ordinal_phrases_pick_by_label_number_or_tree_order() {
        let numbered = snap(vec![
            node("e1", "btn", "Star 1", 50, 50),
            node("e2", "btn", "Star 2", 150, 50),
            node("e3", "btn", "Star 3", 250, 50),
        ]);
        let r = match_snapshot(&numbered, "the third star");
        assert_eq!(r.best().unwrap().id, "e3");
        assert_eq!(r.kind, MatchKind::Ordinal);
        assert!(!r.ambiguous);
        assert!(r.ordinal_note.is_some());
        assert!(r.to_model_text().contains("e3"), "{}", r.to_model_text());

        // Same labels, no numbers: the third matching control in tree order.
        let plain = snap(vec![
            node("e1", "btn", "Star", 50, 50),
            node("e2", "btn", "Star", 150, 50),
            node("e3", "btn", "Star", 250, 50),
        ]);
        let r = match_snapshot(&plain, "third star");
        assert_eq!(r.best().unwrap().id, "e3");
        assert!(r.to_model_text().contains("tree order"), "{}", r.to_model_text());
        assert_eq!(match_snapshot(&plain, "third star").hits.len(), 1);

        // Asking for a plain name with several identical controls is ambiguous.
        let r = match_snapshot(&plain, "star");
        assert!(r.ambiguous);
        assert_eq!(r.hits.iter().filter(|h| (h.score - r.best_score).abs() < 0.01).count(), 3);
        let text = r.to_model_text();
        assert!(text.contains("ambiguous") && text.contains("e1") && text.contains("e2") && text.contains("e3"), "{text}");
    }

    #[test]
    fn ambiguity_lists_candidates_and_missing_answers_say_text_only() {
        let s = snap(vec![
            node("e1", "btn", "Next", 100, 100),
            node("e2", "btn", "Next", 300, 100),
        ]);
        let r = match_snapshot(&s, "Next");
        assert!(r.ambiguous);
        let text = r.to_model_text();
        assert!(text.contains("ambiguous") && text.contains("e1") && text.contains("e2"), "{text}");
        assert!(text.contains("Nothing was clicked"), "{text}");

        let r = match_snapshot(&s, "blue square");
        assert!(r.hits.is_empty());
        let text = r.to_model_text();
        assert!(text.contains("no control") && text.contains("Text-only"), "{text}");

        // No snapshot, empty description, wrong app.
        assert!(locate_tool_text(&serde_json::json!({}), Some(&s)).contains("needs a non-empty"));
        assert!(locate_tool_text(&serde_json::json!({"description":"Next"}), None).contains("no window tree"));
        assert!(locate_tool_text(&serde_json::json!({"description":"Next","app":"Music"}), Some(&s)).contains("not \"Music\""));
        assert!(text_tool(serde_json::json!({"description":"Next"})).contains("e1"));
    }

    #[test]
    fn snake_case_and_prefix_labels_match_by_words() {
        let s = snap(vec![node("e1", "btn", "Next >", 100, 100), node("e2", "btn", "Search or start a new chat", 50, 200)]);
        let r = match_snapshot(&s, "next");
        assert_eq!(r.best().unwrap().id, "e1");
        assert_eq!(r.kind, MatchKind::Contains);
        let r = match_snapshot(&s, "start new chat");
        assert_eq!(r.best().unwrap().id, "e2");
        assert_eq!(r.kind, MatchKind::Words);
    }
}
