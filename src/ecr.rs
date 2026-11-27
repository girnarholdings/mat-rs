use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

const RIGHT_TO_LEFT: &[&str] = &["ar", "fa", "he", "iw", "ur"];
const SOURCES: &[&str] = &[
    "touchscreen",
    "keyboard",
    "mouse",
    "touchpad",
    "stylus",
    "dpad",
    "gamepad",
    "trackball",
    "joystick",
    "touchnavigation",
];
const AM_COMMANDS: &[&str] = &[
    "start",
    "start-activity",
    "startservice",
    "start-service",
    "start-foreground-service",
    "stopservice",
    "stop-service",
    "force-stop",
    "kill",
    "kill-all",
    "broadcast",
    "instrument",
    "stack",
    "task",
    "crash",
    "hang",
    "restart",
    "monitor",
];

#[derive(Debug, Clone)]
pub struct UiNode {
    pub label: String,
    pub names: Vec<String>,
    pub id: String,
    pub bounds: [i32; 4],
    pub parent: Option<usize>,
    pub package: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EcrTrace {
    pub schema: String,
    pub id: String,
    pub adapter: Value,
    pub persona: Value,
    #[serde(default)]
    pub params: Vec<TraceParam>,
    #[serde(default)]
    pub invariants: Vec<TraceCheck>,
    pub steps: Vec<TraceStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceParam {
    pub name: String,
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceCheck {
    pub id: String,
    pub check: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_bug: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceStep {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<String>,
    pub action: Value,
    #[serde(default)]
    pub checkpoints: Vec<TraceCheck>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct BuiltTrace {
    pub trace: EcrTrace,
    pub params_values: BTreeMap<String, String>,
    pub skipped: Vec<String>,
}

fn key_name(raw: &str) -> Option<&'static str> {
    match raw {
        "KEYCODE_BACK" | "4" => Some("Back"),
        "KEYCODE_ENTER" | "66" => Some("Enter"),
        "KEYCODE_HOME" | "3" => Some("Home"),
        "KEYCODE_DEL" | "67" => Some("Backspace"),
        _ => None,
    }
}

fn is_end_key(raw: &str) -> bool {
    matches!(raw, "KEYCODE_MOVE_END" | "123")
}

fn parse_bounds(raw: &str) -> Option<[i32; 4]> {
    let re = Regex::new(r"-?\d+").ok()?;
    let nums: Vec<i32> = re
        .find_iter(raw)
        .filter_map(|m| m.as_str().parse::<i32>().ok())
        .collect();
    if nums.len() == 4 {
        Some([nums[0], nums[1], nums[2], nums[3]])
    } else {
        None
    }
}

fn parse_node_attrs(e: &BytesStart<'_>, parent: Option<usize>) -> Option<UiNode> {
    if e.name().as_ref() != "node" {
        return None;
    }
    let mut text = String::new();
    let mut content_desc = String::new();
    let mut hint = String::new();
    let mut resource_id = String::new();
    let mut bounds_str = String::new();
    let mut package = String::new();

    for attr in e.attributes().flatten() {
        let Ok(val) = attr.normalized_value(XmlVersion::default()) else {
            continue;
        };
        match attr.key.as_ref() {
            "text" => text = val.into_owned(),
            "content-desc" => content_desc = val.into_owned(),
            "hint" => hint = val.into_owned(),
            "resource-id" => resource_id = val.trim().to_string(),
            "bounds" => bounds_str = val.into_owned(),
            "package" => package = val.trim().to_string(),
            _ => {}
        }
    }

    let bounds = parse_bounds(&bounds_str)?;
    let mut names = Vec::new();
    for raw in [text, content_desc, hint] {
        if !raw.trim().is_empty() {
            let norm = raw.replace("\r\n", "\n").replace('\n', " ");
            names.push(norm);
        }
    }
    let label = names.first().cloned().unwrap_or_default();
    Some(UiNode {
        label,
        names,
        id: resource_id,
        bounds,
        parent,
        package,
    })
}

/// Parses an Android `uiautomator` XML hierarchy into flat document-order nodes.
pub fn parse_ui_tree(xml: &str) -> Vec<UiNode> {
    let mut reader = Reader::from_str(xml);
    let mut nodes: Vec<UiNode> = Vec::new();
    let mut stack: Vec<Option<usize>> = Vec::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let parent = stack.last().copied().flatten();
                if let Some(node) = parse_node_attrs(&e, parent) {
                    let idx = nodes.len();
                    nodes.push(node);
                    stack.push(Some(idx));
                } else {
                    stack.push(parent);
                }
            }
            Ok(Event::Empty(e)) => {
                let parent = stack.last().copied().flatten();
                if let Some(node) = parse_node_attrs(&e, parent) {
                    nodes.push(node);
                }
            }
            Ok(Event::End(_)) => {
                stack.pop();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    nodes
}

pub fn read_screen(path: &Path) -> Vec<UiNode> {
    fs::read_to_string(path)
        .map(|xml| parse_ui_tree(&xml))
        .unwrap_or_default()
}

fn percent(x: i32, y: i32, width: i32, height: i32) -> String {
    let px = ((100.0 * f64::from(x) / f64::from(width)).round() as i32).clamp(0, 100);
    let py = ((100.0 * f64::from(y) / f64::from(height)).round() as i32).clamp(0, 100);
    format!("{px}%,{py}%")
}

fn area(bounds: [i32; 4]) -> i64 {
    i64::from(bounds[2] - bounds[0]) * i64::from(bounds[3] - bounds[1])
}

fn contains(bounds: [i32; 4], x: i32, y: i32) -> bool {
    bounds[0] <= x && x <= bounds[2] && bounds[1] <= y && y <= bounds[3]
}

fn inside(nodes: &[UiNode], mut idx: usize, ancestor: usize) -> bool {
    loop {
        if idx == ancestor {
            return true;
        }
        match nodes[idx].parent {
            Some(p) => idx = p,
            None => return false,
        }
    }
}

fn found_by(nodes: &[UiNode], key: &str, name: &str) -> Vec<usize> {
    let found: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| {
            if key == "text" {
                n.names.iter().any(|candidate| candidate == name)
            } else {
                n.id == name || n.id.rsplit('/').next() == Some(name)
            }
        })
        .map(|(i, _)| i)
        .collect();

    let mut above = HashSet::new();
    for &i in &found {
        let mut p = nodes[i].parent;
        while let Some(pi) = p {
            if !above.insert(pi) {
                break;
            }
            p = nodes[pi].parent;
        }
    }
    let mut deepest: Vec<usize> = found.into_iter().filter(|i| !above.contains(i)).collect();
    deepest.sort_by_key(|&i| (nodes[i].bounds[1], nodes[i].bounds[0]));
    deepest
}

fn shows_typed(label: &str, typed: &HashMap<String, String>) -> bool {
    typed.keys().any(|t| t.len() >= 3 && label.contains(t))
}

pub fn target_at(
    nodes: &[UiNode],
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    typed: &HashMap<String, String>,
) -> (Option<Value>, Option<[i32; 4]>, Option<String>) {
    let mut hits: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| contains(n.bounds, x, y) && (!n.label.is_empty() || !n.id.is_empty()))
        .map(|(i, _)| i)
        .collect();
    hits.sort_by_key(|&i| area(nodes[i].bounds));

    for key in ["text", "id"] {
        for &hit in &hits {
            let name = if key == "text" {
                &nodes[hit].label
            } else {
                &nodes[hit].id
            };
            if name.is_empty()
                || name.contains("${")
                || name.len() > 80
                || name.contains('\n')
                || name != name.trim()
            {
                continue;
            }
            let value = if key == "text" {
                if let Some(param_name) = typed.get(name) {
                    json!({ "param": param_name })
                } else if shows_typed(name, typed) {
                    continue;
                } else {
                    json!(name)
                }
            } else if shows_typed(name, typed) {
                continue;
            } else {
                json!(name)
            };

            let found = found_by(nodes, key, name);
            let mut chosen: Vec<usize> = found
                .iter()
                .copied()
                .filter(|&i| inside(nodes, i, hit))
                .collect();
            let under_chosen: Vec<usize> = chosen
                .iter()
                .copied()
                .filter(|&i| contains(nodes[i].bounds, x, y))
                .collect();
            if !under_chosen.is_empty() {
                chosen = under_chosen;
            }
            let Some(&chosen_idx) = chosen.first() else {
                continue;
            };
            let b = nodes[chosen_idx].bounds;

            if key == "id"
                && width > 0
                && height > 0
                && 2 * area(b) >= i64::from(width) * i64::from(height)
            {
                break;
            }

            let finger = nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| contains(n.bounds, x, y))
                .min_by_key(|(_, n)| area(n.bounds))
                .map(|(_, n)| n.bounds)
                .unwrap_or(b);
            let cx = (b[0] + b[2]) / 2;
            let cy = (b[1] + b[3]) / 2;
            let same = contains(finger, cx, cy);

            let mut target = Map::new();
            target.insert(key.into(), value);
            if found.len() > 1
                && let Some(pos) = found.iter().position(|&i| i == chosen_idx)
            {
                target.insert("index".into(), json!(pos));
            }
            let inside_it = if !same && contains(b, x, y) && b[2] > b[0] && b[3] > b[1] {
                Some(percent(x - b[0], y - b[1], b[2] - b[0], b[3] - b[1]))
            } else {
                None
            };
            return (Some(Value::Object(target)), Some(b), inside_it);
        }
    }

    if width > 0 && height > 0 {
        return (Some(json!({ "point": percent(x, y, width, height) })), None, None);
    }
    (None, None, None)
}

fn end_of(
    nodes: &[UiNode],
    bounds: Option<[i32; 4]>,
    x: i32,
    y: i32,
    rtl: bool,
) -> Option<String> {
    let b = bounds?;
    if b[2] <= b[0] || b[3] <= b[1] {
        return None;
    }
    let tapped: HashSet<usize> = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| contains(n.bounds, x, y))
        .map(|(i, _)| i)
        .collect();

    for side in [97, 90, 80, 70, 60] {
        let across = if rtl { 100 - side } else { side };
        let px = f64::from(b[0]) + f64::from(b[2] - b[0]) * f64::from(across) / 100.0;
        let py = f64::from(b[1]) + f64::from(b[3] - b[1]) * 0.9;
        let covered = nodes.iter().enumerate().any(|(i, n)| {
            !tapped.contains(&i)
                && f64::from(n.bounds[0]) <= px
                && px <= f64::from(n.bounds[2])
                && f64::from(n.bounds[1]) <= py
                && py <= f64::from(n.bounds[3])
        });
        if !covered {
            return Some(format!("{across}%,90%"));
        }
    }
    None
}

fn ends_of(
    direction: &str,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    width: i32,
    height: i32,
) -> Option<(String, String)> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let start = percent(x1, y1, width, height);
    let stop = percent(x2, y2, width, height);
    let parse_pt = |pt: &str| -> (i32, i32) {
        let mut it = pt.split(',').map(|p| p.trim_end_matches('%').parse().unwrap_or(0));
        (it.next().unwrap_or(0), it.next().unwrap_or(0))
    };
    let (a1, b1) = parse_pt(&start);
    let (a2, b2) = parse_pt(&stop);
    let moves = match direction {
        "UP" => b2 < b1,
        "DOWN" => b2 > b1,
        "LEFT" => a2 < a1,
        "RIGHT" => a2 > a1,
        _ => false,
    };
    if moves { Some((start, stop)) } else { None }
}

fn input_args(fields: &[&str]) -> Vec<String> {
    if fields.len() < 2 {
        return Vec::new();
    }
    let joined = fields[1..].join(" ");
    let mut words: Vec<String> = joined.split_whitespace().map(str::to_string).collect();
    if words.first().map(String::as_str) != Some("input") {
        return Vec::new();
    }
    words.remove(0);
    while let Some(first) = words.first().map(String::as_str) {
        if SOURCES.contains(&first) {
            words.remove(0);
        } else if first == "-d" {
            words.remove(0);
            if !words.is_empty() {
                words.remove(0);
            }
        } else {
            break;
        }
    }
    words
}

fn launch_of(fields: &[&str], app_id: &str) -> Option<String> {
    if fields.first().copied() != Some("shell") || fields.len() < 2 {
        return None;
    }
    let joined = fields[1..].join(" ");
    let words: Vec<&str> = joined.split_whitespace().collect();
    let first = *words.first()?;
    if first == "monkey" {
        let matched = words
            .windows(2)
            .any(|w| w[0] == "-p" && !app_id.is_empty() && w[1] == app_id);
        return Some(if matched { "launch" } else { "monkey" }.into());
    }
    if first == "am" {
        let cmd = match words.get(1).copied() {
            Some(c) if AM_COMMANDS.contains(&c) => c,
            Some(_) => "other",
            None => "",
        };
        if !app_id.is_empty()
            && matches!(cmd, "start" | "start-activity")
            && words[2..]
                .iter()
                .any(|w| *w == app_id || w.starts_with(&format!("{app_id}/")))
        {
            return Some("launch".into());
        }
        return Some(format!("am {cmd}").trim().to_string());
    }
    None
}

fn text_typed_with_adb(fields: &[&str]) -> String {
    if fields.len() < 2 {
        return String::new();
    }
    let raw = fields[1..].join(" ");
    let sources_pat = SOURCES.join("|");
    let re = Regex::new(&format!(r"(?s)\binput\s+(?:(?:{sources_pat})\s+)?text\s+(.*)$"))
        .expect("valid regex");
    let mut text = re
        .captures(&raw)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_default();
    if text.len() >= 2
        && ((text.starts_with('\'') && text.ends_with('\''))
            || (text.starts_with('"') && text.ends_with('"')))
    {
        text = text[1..text.len() - 1].to_string();
    }
    let unescape = Regex::new(r"\\(.)").expect("valid regex");
    unescape
        .replace_all(&text, "$1")
        .replace("%s", " ")
}

struct TraceState {
    steps: Vec<TraceStep>,
    step_end_at: Vec<Option<String>>,
    step_from_end: Vec<bool>,
    params: Vec<TraceParam>,
    values: HashMap<String, String>,
    skipped: Vec<String>,
    nodes: Vec<UiNode>,
    width: i32,
    height: i32,
    screen: Option<String>,
    last_screen: Option<String>,
    front: Option<String>,
    at_end: Option<String>,
    keyboard: Option<String>,
    rtl: bool,
}

impl TraceState {
    fn new(rtl: bool) -> Self {
        Self {
            steps: Vec::new(),
            step_end_at: Vec::new(),
            step_from_end: Vec::new(),
            params: Vec::new(),
            values: HashMap::new(),
            skipped: Vec::new(),
            nodes: Vec::new(),
            width: 0,
            height: 0,
            screen: None,
            last_screen: None,
            front: None,
            at_end: None,
            keyboard: None,
            rtl,
        }
    }

    fn erase_from_the_end(&mut self) {
        if let Some(last) = self.steps.last_mut()
            && last.action.get("kind").and_then(Value::as_str) == Some("tapOn")
            && let Some(Some(end_at)) = self.step_end_at.last()
            && let Some(obj) = last.action.as_object_mut()
        {
            obj.insert("at".into(), json!(end_at));
        }
    }

    fn add_step(
        &mut self,
        action: Value,
        seen_point: Option<[i32; 2]>,
        seen_bounds: Option<[i32; 4]>,
        seen_from_to: Option<([i32; 2], [i32; 2])>,
    ) {
        if let Some(ae) = self.at_end.take() {
            self.skipped.push(ae);
        }
        let mut ev = Map::new();
        if let Some(sc) = &self.screen {
            ev.insert("screen".into(), json!(sc));
        }
        if let Some(pt) = seen_point {
            ev.insert("point".into(), json!(pt));
        }
        if let Some(b) = seen_bounds {
            ev.insert("bounds".into(), json!(b));
        }
        if let Some((f, t)) = seen_from_to {
            ev.insert("from".into(), json!(f));
            ev.insert("to".into(), json!(t));
        }
        if self.width > 0
            && self.height > 0
            && (ev.contains_key("point") || ev.contains_key("from"))
        {
            ev.insert("size".into(), json!([self.width, self.height]));
        }
        let evidence = if ev.is_empty() {
            None
        } else {
            Some(Value::Object(ev))
        };
        let id = format!("s{}", self.steps.len() + 1);
        self.steps.push(TraceStep {
            id,
            intent: None,
            action,
            checkpoints: Vec::new(),
            evidence,
        });
        self.step_end_at.push(None);
        self.step_from_end.push(false);
        self.last_screen = None;
    }

    fn named(&mut self, text: &str) -> String {
        if let Some(existing) = self.values.get(text) {
            return existing.clone();
        }
        let name = format!("TEXT_{}", self.values.len() + 1);
        self.values.insert(text.to_string(), name.clone());
        self.params.push(TraceParam {
            name: name.clone(),
            secret: true,
            description: "A text the agent typed".into(),
        });
        name
    }
}

/// Builds an ECR `trace.json` + `trace.params.json` from `actions.tsv` lines and saved XML trees.
pub fn build_trace(
    log_lines: &[String],
    persona: &Value,
    app_id: &str,
    now_iso: &str,
    model: Option<&str>,
) -> BuiltTrace {
    let locale_lang = persona
        .get("locale")
        .and_then(Value::as_str)
        .unwrap_or("")
        .replace('_', "-")
        .split('-')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut st = TraceState::new(RIGHT_TO_LEFT.contains(&locale_lang.as_str()));

    st.add_step(
        json!({ "kind": "launchApp", "appId": app_id, "clearState": true }),
        None,
        None,
        None,
    );

    for raw_line in log_lines {
        let line = raw_line.trim_end_matches('\n');
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 3 {
            continue;
        }
        match fields[1] {
            "screen" => {
                let p = Path::new(fields[2]);
                st.nodes = read_screen(p);
                st.front = st.nodes.first().map(|n| n.package.clone());
                let stem = p.file_stem().and_then(|s| s.to_str()).map(str::to_string);
                st.screen = stem.clone();
                st.last_screen = stem;
                if fields.len() >= 5
                    && let (Ok(w), Ok(h)) = (fields[3].parse::<i32>(), fields[4].parse::<i32>())
                {
                    st.width = w;
                    st.height = h;
                }
            }
            "tree" => {
                let seen = read_screen(Path::new(fields[2]));
                if !seen.is_empty() {
                    st.front = Some(seen[0].package.clone());
                    st.nodes = seen;
                }
            }
            "type" => {
                st.erase_from_the_end();
                st.add_step(json!({ "kind": "eraseText" }), None, None, None);
                if !fields[2].is_empty() {
                    let pname = st.named(fields[2]);
                    st.add_step(
                        json!({ "kind": "inputText", "text": { "param": pname } }),
                        None,
                        None,
                        None,
                    );
                }
            }
            "keyboard" => {
                st.keyboard = Some(fields[2].to_string());
            }
            "adb" => {
                let mut shown = st.keyboard.as_deref() == Some("shown");
                st.keyboard = None;
                let args = input_args(&fields[2..]);
                let launch = if args.is_empty() {
                    launch_of(&fields[2..], app_id)
                } else {
                    None
                };

                if launch.as_deref() == Some("launch") {
                    if st.front.as_deref() != Some(app_id) {
                        st.add_step(json!({ "kind": "launchApp", "appId": app_id }), None, None, None);
                        st.front = Some(app_id.to_string());
                    }
                } else if launch.is_some() {
                    st.skipped.push(line.trim().to_string());
                } else if args.first().map(String::as_str) == Some("tap") && args.len() >= 3 {
                    if let (Ok(x), Ok(y)) = (args[1].parse::<i32>(), args[2].parse::<i32>()) {
                        let (target, bounds, inside_it) =
                            target_at(&st.nodes, x, y, st.width, st.height, &st.values);
                        if let Some(t) = target {
                            let mut action = Map::new();
                            action.insert("kind".into(), json!("tapOn"));
                            action.insert("target".into(), t);
                            if let Some(at) = inside_it {
                                action.insert("at".into(), json!(at));
                            }
                            let computed_end = end_of(&st.nodes, bounds, x, y, st.rtl);
                            st.add_step(Value::Object(action), Some([x, y]), bounds, None);
                            if let Some(slot) = st.step_end_at.last_mut() {
                                *slot = computed_end;
                            }
                        } else {
                            st.skipped.push(line.trim().to_string());
                        }
                    } else {
                        st.skipped.push(line.trim().to_string());
                    }
                } else if args.first().map(String::as_str) == Some("swipe") && args.len() >= 5 {
                    if let (Ok(x1), Ok(y1), Ok(x2), Ok(y2)) = (
                        args[1].parse::<i32>(),
                        args[2].parse::<i32>(),
                        args[3].parse::<i32>(),
                        args[4].parse::<i32>(),
                    ) {
                        if (x2 - x1).abs() <= 10 && (y2 - y1).abs() <= 10 {
                            let (target, bounds, inside_it) =
                                target_at(&st.nodes, x1, y1, st.width, st.height, &st.values);
                            if let Some(t) = target {
                                let mut action = Map::new();
                                action.insert("kind".into(), json!("longPressOn"));
                                action.insert("target".into(), t);
                                if let Some(at) = inside_it {
                                    action.insert("at".into(), json!(at));
                                }
                                st.add_step(Value::Object(action), Some([x1, y1]), bounds, None);
                            } else {
                                st.skipped.push(line.trim().to_string());
                            }
                        } else {
                            let direction = if (x2 - x1).abs() > (y2 - y1).abs() {
                                if x2 < x1 { "LEFT" } else { "RIGHT" }
                            } else if y2 < y1 {
                                "UP"
                            } else {
                                "DOWN"
                            };
                            let mut action = Map::new();
                            action.insert("kind".into(), json!("swipe"));
                            action.insert("direction".into(), json!(direction));
                            if let Some((from_pt, to_pt)) =
                                ends_of(direction, x1, y1, x2, y2, st.width, st.height)
                            {
                                action.insert("from".into(), json!(from_pt));
                                action.insert("to".into(), json!(to_pt));
                            }
                            st.add_step(
                                Value::Object(action),
                                None,
                                None,
                                Some(([x1, y1], [x2, y2])),
                            );
                        }
                    } else {
                        st.skipped.push(line.trim().to_string());
                    }
                } else if args.first().map(String::as_str) == Some("keyevent")
                    && args.len() >= 2
                    && args[1..]
                        .iter()
                        .all(|k| key_name(k).is_some() || is_end_key(k))
                {
                    for key in &args[1..] {
                        let erasing = st
                            .steps
                            .last()
                            .and_then(|s| s.action.get("kind").and_then(Value::as_str))
                            == Some("eraseText")
                            && st.step_from_end.last().copied().unwrap_or(false);
                        if is_end_key(key) {
                            if st.at_end.is_none() {
                                st.at_end = Some(line.trim().to_string());
                            }
                        } else if key_name(key) == Some("Backspace") && erasing {
                            st.at_end = None;
                            if let Some(last) = st.steps.last_mut()
                                && let Some(obj) = last.action.as_object_mut()
                            {
                                let n = obj
                                    .get("characters")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0);
                                obj.insert("characters".into(), json!(n + 1));
                            }
                        } else if key_name(key) == Some("Backspace") && st.at_end.is_some() {
                            st.at_end = None;
                            st.erase_from_the_end();
                            st.add_step(
                                json!({ "kind": "eraseText", "characters": 1 }),
                                None,
                                None,
                                None,
                            );
                            if let Some(flag) = st.step_from_end.last_mut() {
                                *flag = true;
                            }
                        } else if key_name(key) == Some("Back") && shown {
                            shown = false;
                            st.add_step(json!({ "kind": "hideKeyboard" }), None, None, None);
                        } else if let Some(kn) = key_name(key) {
                            st.add_step(
                                json!({ "kind": "pressKey", "key": kn }),
                                None,
                                None,
                                None,
                            );
                        }
                    }
                } else if args.first().map(String::as_str) == Some("text") {
                    let typed_text = text_typed_with_adb(&fields[2..]);
                    if !typed_text.is_empty() {
                        let pname = st.named(&typed_text);
                        st.add_step(
                            json!({ "kind": "inputText", "text": { "param": pname } }),
                            None,
                            None,
                            None,
                        );
                    }
                } else if !args.is_empty() {
                    st.skipped.push(line.trim().to_string());
                }
            }
            _ => {}
        }
    }

    if let Some(ae) = st.at_end.take() {
        st.skipped.push(ae);
    }

    let steps = st.steps;
    let params = st.params;
    let values = st.values;
    let skipped = st.skipped;
    let last_screen = st.last_screen;

    let pid = persona
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let mut context = Map::new();
    context.insert("platform".into(), json!("android"));
    if let Some(dev) = persona.get("device").and_then(Value::as_object) {
        for (src, dst) in [
            ("name", "device"),
            ("font_scale", "fontScale"),
            ("theme", "theme"),
        ] {
            if let Some(v) = dev.get(src)
                && !v.is_null()
            {
                context.insert(dst.into(), v.clone());
            }
        }
    }
    let mut who = Map::new();
    who.insert("id".into(), json!(pid));
    who.insert(
        "profile".into(),
        json!(persona.get("profile").and_then(Value::as_str).unwrap_or("")),
    );
    who.insert(
        "goal".into(),
        json!(persona.get("goal").and_then(Value::as_str).unwrap_or("")),
    );
    if let Some(loc) = persona.get("locale").and_then(Value::as_str)
        && !loc.is_empty()
    {
        who.insert("locale".into(), json!(loc));
    }
    who.insert("context".into(), Value::Object(context));

    let stamp: String = now_iso
        .chars()
        .take(19)
        .filter(|&c| c != ':' && c != '-')
        .collect();
    let mut prov = Map::new();
    prov.insert("exploredAt".into(), json!(now_iso));
    prov.insert("agent".into(), json!("mobile-agent-testers"));
    if let Some(m) = model
        && !m.is_empty()
    {
        prov.insert("model".into(), json!(m));
    }

    let trace = EcrTrace {
        schema: "ecr.trace/0".into(),
        id: format!("{pid}-{stamp}"),
        adapter: json!({ "id": "mobile-maestro" }),
        persona: Value::Object(who),
        params,
        invariants: Vec::new(),
        steps,
        evidence: last_screen.map(|ls| json!({ "lastScreen": ls })),
        provenance: Some(Value::Object(prov)),
    };

    let params_values: BTreeMap<String, String> =
        values.into_iter().map(|(text, name)| (name, text)).collect();

    BuiltTrace {
        trace,
        params_values,
        skipped,
    }
}

/// Validates an ECR trace structure before compiling to Maestro.
pub fn validate_trace(trace: &EcrTrace) -> Result<()> {
    if trace.schema != "ecr.trace/0" {
        bail!("unsupported trace schema: {:?} (expected \"ecr.trace/0\")", trace.schema);
    }
    if trace.id.trim().is_empty() {
        bail!("trace id must not be empty");
    }
    if trace.steps.is_empty() {
        bail!("trace must contain at least one step");
    }
    let declared_params: HashSet<&str> = trace.params.iter().map(|p| p.name.as_str()).collect();
    let mut seen_ids = HashSet::new();
    for step in &trace.steps {
        if !seen_ids.insert(step.id.as_str()) {
            bail!("duplicate step id: {}", step.id);
        }
        let kind = step
            .action
            .get("kind")
            .and_then(Value::as_str)
            .context("step action missing string 'kind'")?;
        match kind {
            "launchApp" | "tapOn" | "longPressOn" | "inputText" | "eraseText" | "swipe"
            | "pressKey" | "hideKeyboard" => {}
            other => bail!("unsupported action kind in step {}: {other:?}", step.id),
        }
        if let Some(param_name) = step
            .action
            .get("text")
            .and_then(|t| t.get("param"))
            .and_then(Value::as_str)
            && !declared_params.contains(param_name)
        {
            bail!(
                "step {} references undeclared param {:?}",
                step.id,
                param_name
            );
        }
    }
    Ok(())
}

fn render_text_or_param(v: &Value) -> Result<String> {
    if let Some(s) = v.as_str() {
        return Ok(s.to_string());
    }
    if let Some(p) = v.get("param").and_then(Value::as_str) {
        return Ok(format!("${{{p}}}"));
    }
    bail!("expected string or {{\"param\": ...}}, got {v}")
}

fn compile_target_map(target: &Value, at: Option<&str>) -> Result<serde_yaml_ng::Mapping> {
    let obj = target
        .as_object()
        .context("action target must be a JSON object")?;
    let mut m = serde_yaml_ng::Mapping::new();
    if let Some(t) = obj.get("text") {
        m.insert(
            serde_yaml_ng::Value::String("text".into()),
            serde_yaml_ng::Value::String(render_text_or_param(t)?),
        );
    } else if let Some(id) = obj.get("id") {
        m.insert(
            serde_yaml_ng::Value::String("id".into()),
            serde_yaml_ng::Value::String(render_text_or_param(id)?),
        );
    } else if let Some(pt) = obj.get("point").and_then(Value::as_str) {
        m.insert(
            serde_yaml_ng::Value::String("point".into()),
            serde_yaml_ng::Value::String(pt.into()),
        );
    } else {
        bail!("target must contain text, id, or point: {target}");
    }

    if let Some(idx) = obj.get("index").and_then(Value::as_i64) {
        m.insert(
            serde_yaml_ng::Value::String("index".into()),
            serde_yaml_ng::Value::Number(idx.into()),
        );
    }
    if let Some(at_pt) = at {
        m.insert(
            serde_yaml_ng::Value::String("point".into()),
            serde_yaml_ng::Value::String(at_pt.into()),
        );
    }
    Ok(m)
}

fn compile_check(check: &TraceCheck) -> Result<serde_yaml_ng::Value> {
    let kind = check
        .check
        .get("kind")
        .and_then(Value::as_str)
        .context("check missing 'kind'")?;
    let target = check
        .check
        .get("target")
        .context("check missing 'target'")?;
    let maestro_cmd = match kind {
        "visible" => "assertVisible",
        "notVisible" => "assertNotVisible",
        other => bail!("unsupported check kind: {other:?}"),
    };
    let target_map = compile_target_map(target, None)?;
    let mut outer = serde_yaml_ng::Mapping::new();
    outer.insert(
        serde_yaml_ng::Value::String(maestro_cmd.into()),
        serde_yaml_ng::Value::Mapping(target_map),
    );
    Ok(serde_yaml_ng::Value::Mapping(outer))
}

/// Compiles an `ecr.trace/0` trace directly to a deterministic Maestro `.flow.yaml` file.
pub fn compile_to_maestro(trace: &EcrTrace) -> Result<String> {
    validate_trace(trace)?;

    let app_id = trace
        .steps
        .iter()
        .find_map(|s| {
            if s.action.get("kind").and_then(Value::as_str) == Some("launchApp") {
                s.action.get("appId").and_then(Value::as_str)
            } else {
                None
            }
        })
        .unwrap_or("com.example.app");

    let mut commands: Vec<serde_yaml_ng::Value> = Vec::new();

    for step in &trace.steps {
        let kind = step
            .action
            .get("kind")
            .and_then(Value::as_str)
            .context("missing action.kind")?;

        let cmd = match kind {
            "launchApp" => {
                let mut m = serde_yaml_ng::Mapping::new();
                if let Some(aid) = step.action.get("appId").and_then(Value::as_str) {
                    m.insert("appId".into(), aid.into());
                }
                if let Some(clear) = step.action.get("clearState").and_then(Value::as_bool) {
                    m.insert("clearState".into(), clear.into());
                }
                let mut outer = serde_yaml_ng::Mapping::new();
                outer.insert("launchApp".into(), serde_yaml_ng::Value::Mapping(m));
                serde_yaml_ng::Value::Mapping(outer)
            }
            "tapOn" | "longPressOn" => {
                let target = step
                    .action
                    .get("target")
                    .with_context(|| format!("step {} missing target", step.id))?;
                let at = step.action.get("at").and_then(Value::as_str);
                let target_map = compile_target_map(target, at)?;
                let mut outer = serde_yaml_ng::Mapping::new();
                outer.insert(kind.into(), serde_yaml_ng::Value::Mapping(target_map));
                serde_yaml_ng::Value::Mapping(outer)
            }
            "inputText" => {
                let text = step
                    .action
                    .get("text")
                    .with_context(|| format!("step {} missing text", step.id))?;
                let rendered = render_text_or_param(text)?;
                let mut outer = serde_yaml_ng::Mapping::new();
                outer.insert("inputText".into(), rendered.into());
                serde_yaml_ng::Value::Mapping(outer)
            }
            "eraseText" => {
                let mut outer = serde_yaml_ng::Mapping::new();
                if let Some(n) = step.action.get("characters").and_then(Value::as_u64) {
                    outer.insert("eraseText".into(), serde_yaml_ng::Value::Number(n.into()));
                } else {
                    outer.insert("eraseText".into(), serde_yaml_ng::Value::Number(50.into()));
                }
                serde_yaml_ng::Value::Mapping(outer)
            }
            "swipe" => {
                let mut m = serde_yaml_ng::Mapping::new();
                if let (Some(from_pt), Some(to_pt)) = (
                    step.action.get("from").and_then(Value::as_str),
                    step.action.get("to").and_then(Value::as_str),
                ) {
                    m.insert("start".into(), from_pt.into());
                    m.insert("end".into(), to_pt.into());
                } else if let Some(dir) = step.action.get("direction").and_then(Value::as_str) {
                    m.insert("direction".into(), dir.into());
                }
                let mut outer = serde_yaml_ng::Mapping::new();
                outer.insert("swipe".into(), serde_yaml_ng::Value::Mapping(m));
                serde_yaml_ng::Value::Mapping(outer)
            }
            "pressKey" => {
                let key = step
                    .action
                    .get("key")
                    .and_then(Value::as_str)
                    .with_context(|| format!("step {} missing key", step.id))?;
                let mut outer = serde_yaml_ng::Mapping::new();
                outer.insert("pressKey".into(), key.into());
                serde_yaml_ng::Value::Mapping(outer)
            }
            "hideKeyboard" => serde_yaml_ng::Value::String("hideKeyboard".into()),
            other => bail!("unsupported action kind: {other:?}"),
        };
        commands.push(cmd);

        for cp in &step.checkpoints {
            commands.push(compile_check(cp)?);
        }
        for inv in &trace.invariants {
            commands.push(compile_check(inv)?);
        }
    }

    let body = serde_yaml_ng::to_string(&commands).context("failed to serialize Maestro YAML")?;
    Ok(format!("appId: {app_id}\n---\n{body}"))
}
