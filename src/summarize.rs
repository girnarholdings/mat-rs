use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::personas::Persona;

const REPO_URL: &str = "https://github.com/pierridotite/mobile-agent-testers";
const RESULTS_ORDER: &[&str] = &["yes", "unclear", "no"];
const GOALS_ORDER: &[&str] = &["yes", "partly", "no"];
const IMPACTS_ORDER: &[&str] = &["high", "medium", "low"];
const AREAS: &[&str] = &[
    "onboarding",
    "navigation",
    "copy",
    "layout",
    "feedback",
    "trust",
    "performance",
    "feature",
    "accessibility",
    "translation",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub id: usize,
    pub persona: String,
    pub severity: String,
    pub title: String,
    pub screen: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReproductionRow {
    pub persona: String,
    pub result: String,
    pub evidence: Vec<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Improvement {
    pub title: String,
    pub area: String,
    pub impact: String,
    pub why: String,
    pub screen: String,
    pub screens: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalkthroughRow {
    pub persona: String,
    pub goal: String,
    pub actions: Option<f64>,
    pub score: Option<f64>,
    pub ideas: Vec<Improvement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupedIssue {
    pub severity: String,
    pub title: String,
    pub personas: Vec<String>,
    pub screens: Vec<String>,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryReport {
    pub findings_count: usize,
    pub personas_count: usize,
    pub average_score: Option<f64>,
    pub grouped_issues: Vec<GroupedIssue>,
    pub reproduction_title: Option<String>,
    pub reproduction: Vec<ReproductionRow>,
    pub walkthrough: Vec<WalkthroughRow>,
}

fn severity_rank(s: &str) -> usize {
    match s {
        "blocker" => 0,
        "major" => 1,
        "minor" => 2,
        "cosmetic" => 3,
        _ => 9,
    }
}

fn value_number(v: Option<&Value>) -> Option<f64> {
    v.and_then(|x| x.as_f64())
}

fn value_text(v: Option<&Value>, default: &str) -> String {
    let Some(v) = v else {
        return default.to_string();
    };
    let s = match v {
        Value::Null | Value::Bool(_) => String::new(),
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Array(arr) => arr
            .iter()
            .map(|item| value_text(Some(item), ""))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(_) => v.to_string(),
    };
    if s.is_empty() { default.to_string() } else { s }
}

fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

/// Discovers `findings.json` files under a collected run directory.
/// Supports both upstream `*/results/<persona>/findings.json` and direct `<persona>/findings.json`.
fn discover_findings_files(run_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut stack = vec![run_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.path());
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().and_then(|n| n.to_str()) == Some("enc") {
                    continue;
                }
                stack.push(path);
            } else if path.file_name().and_then(|n| n.to_str()) == Some("findings.json")
                && let Some(persona) = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
            {
                found.push((persona.to_string(), path));
            }
        }
    }
    found.sort_by(|a, b| a.1.cmp(&b.1));
    found
}

fn discover_bug_report_title(run_dir: &Path) -> Option<String> {
    let mut stack = vec![run_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.path());
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.file_name().and_then(|n| n.to_str()) == Some("bug_report.md")
                && let Ok(content) = fs::read_to_string(&path)
                && let Some(first) = content.trim().lines().next()
            {
                return Some(first.trim_start_matches('#').trim().to_string());
            }
        }
    }
    None
}

pub fn summarize_run(run_dir: &Path) -> Result<SummaryReport> {
    let files = discover_findings_files(run_dir);
    let mut findings = Vec::new();
    let mut scores = Vec::new();
    let mut reproduction = Vec::new();
    let mut walkthrough = Vec::new();

    for (persona, path) in files {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(Value::Object(data)) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };

        if let Some(score) = value_number(data.get("score")) {
            scores.push(score);
        }

        if let Some(Value::Array(issues)) = data.get("issues") {
            for item in issues {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                findings.push(Finding {
                    id: findings.len() + 1,
                    persona: persona.clone(),
                    severity: value_text(obj.get("severity"), "?").to_ascii_lowercase(),
                    title: value_text(obj.get("title"), "?"),
                    screen: value_text(obj.get("screen"), ""),
                });
            }
        }

        let repro_ans = value_text(data.get("reproduced"), "").to_ascii_lowercase();
        if !repro_ans.is_empty() {
            let result = if RESULTS_ORDER.contains(&repro_ans.as_str()) {
                repro_ans
            } else {
                "unclear".to_string()
            };
            let evidence = data
                .get("evidence")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().map(|x| value_text(Some(x), "")).collect())
                .unwrap_or_default();
            reproduction.push(ReproductionRow {
                persona: persona.clone(),
                result,
                evidence,
                note: value_text(data.get("note"), ""),
            });
        }

        let goal = value_text(data.get("goal_reached"), "").to_ascii_lowercase();
        let mut ideas = Vec::new();
        if let Some(Value::Array(imps)) = data.get("improvements") {
            for item in imps {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let title = value_text(obj.get("title"), "");
                if title.is_empty() {
                    continue;
                }
                let area_raw = value_text(obj.get("area"), "").to_ascii_lowercase();
                let area = if AREAS.contains(&area_raw.as_str()) {
                    area_raw
                } else {
                    "other".to_string()
                };
                let impact_raw = value_text(obj.get("impact"), "").to_ascii_lowercase();
                let impact = if IMPACTS_ORDER.contains(&impact_raw.as_str()) {
                    impact_raw
                } else {
                    "?".to_string()
                };
                let screens = obj
                    .get("screens")
                    .and_then(|v| v.as_array())
                    .map(|arr| arr.iter().map(|x| value_text(Some(x), "")).collect())
                    .unwrap_or_default();
                ideas.push(Improvement {
                    title,
                    area,
                    impact,
                    why: value_text(obj.get("why"), ""),
                    screen: value_text(obj.get("screen"), ""),
                    screens,
                });
            }
        }
        if !goal.is_empty() || !ideas.is_empty() {
            let norm_goal = if GOALS_ORDER.contains(&goal.as_str()) {
                goal
            } else if goal.is_empty() {
                String::new()
            } else {
                "?".to_string()
            };
            walkthrough.push(WalkthroughRow {
                persona: persona.clone(),
                goal: norm_goal,
                actions: value_number(data.get("actions")),
                score: value_number(data.get("score")),
                ideas,
            });
        }
    }

    // Group identical titles (case-insensitive)
    let mut grouped_map: BTreeMap<String, Vec<&Finding>> = BTreeMap::new();
    for f in &findings {
        grouped_map
            .entry(f.title.to_ascii_lowercase())
            .or_default()
            .push(f);
    }

    let mut grouped_issues: Vec<GroupedIssue> = grouped_map
        .into_values()
        .map(|group| {
            let title = group[0].title.clone();
            let sev = group
                .iter()
                .map(|f| f.severity.as_str())
                .min_by_key(|s| severity_rank(s))
                .unwrap_or("?")
                .to_string();
            let personas: Vec<String> = group
                .iter()
                .map(|f| f.persona.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let screens: Vec<String> = group
                .iter()
                .filter(|f| !f.screen.is_empty())
                .map(|f| f.screen.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            GroupedIssue {
                severity: sev,
                title,
                personas,
                screens,
                count: group.len(),
            }
        })
        .collect();

    grouped_issues.sort_by(|a, b| {
        severity_rank(&a.severity)
            .cmp(&severity_rank(&b.severity))
            .then_with(|| b.personas.len().cmp(&a.personas.len()))
            .then_with(|| {
                a.title
                    .to_ascii_lowercase()
                    .cmp(&b.title.to_ascii_lowercase())
            })
    });

    let all_personas: BTreeSet<&str> = findings.iter().map(|f| f.persona.as_str()).collect();
    let average_score = if scores.is_empty() {
        None
    } else {
        Some(scores.iter().sum::<f64>() / scores.len() as f64)
    };

    Ok(SummaryReport {
        findings_count: findings.len(),
        personas_count: all_personas.len(),
        average_score,
        grouped_issues,
        reproduction_title: discover_bug_report_title(run_dir),
        reproduction,
        walkthrough,
    })
}

fn persona_device_info(p: Option<&Persona>) -> (String, String, String) {
    let Some(p) = p else {
        return (String::new(), String::new(), String::new());
    };
    let d = &p.device;
    let name = if let Some(n) = &d.name {
        n.clone()
    } else if let Some(sim) = &d.simulator {
        format!(
            "{sim}, iOS {}",
            d.ios.map(|i| i.to_string()).unwrap_or_else(|| "?".into())
        )
    } else {
        String::new()
    };
    let size = if let Some(fs) = d.font_scale {
        format!("x{fs}")
    } else {
        d.text_size.clone().unwrap_or_default()
    };
    (name, p.locale.clone().unwrap_or_default(), size)
}

pub fn render_markdown(
    report: &SummaryReport,
    personas: &[Persona],
    include_credit: bool,
) -> String {
    let by_id: HashMap<&str, &Persona> = personas.iter().map(|p| (p.id.as_str(), p)).collect();
    let mut lines = vec!["# Agent test summary".to_string(), String::new()];

    let reproduced = !report.reproduction.is_empty();
    if reproduced {
        lines.push("## Reproduction".into());
        lines.push(String::new());
        if let Some(title) = &report.reproduction_title {
            lines.push(format!("Bug: {}", cell(title)));
        }
        let yes = report
            .reproduction
            .iter()
            .filter(|r| r.result == "yes")
            .count();
        let no = report
            .reproduction
            .iter()
            .filter(|r| r.result == "no")
            .count();
        let unclear = report
            .reproduction
            .iter()
            .filter(|r| r.result == "unclear")
            .count();
        lines.push(format!(
            "Reproduced on {yes} of {} devices, not reproduced on {no}, unclear on {unclear}. Open the evidence screenshots before you trust a row.",
            report.reproduction.len()
        ));
        lines.push(String::new());
        lines.push(
            "| Reproduced | Persona | Device | Language | Text size | Evidence | Note |".into(),
        );
        lines.push("|---|---|---|---|---|---|---|".into());
        let mut sorted = report.reproduction.clone();
        sorted.sort_by(|a, b| {
            let ra = RESULTS_ORDER
                .iter()
                .position(|&x| x == a.result)
                .unwrap_or(9);
            let rb = RESULTS_ORDER
                .iter()
                .position(|&x| x == b.result)
                .unwrap_or(9);
            ra.cmp(&rb).then_with(|| a.persona.cmp(&b.persona))
        });
        for r in sorted {
            let (dev, loc, size) = persona_device_info(by_id.get(r.persona.as_str()).copied());
            lines.push(format!(
                "| {} | {} | {} | {} | {} | {} | {} |",
                r.result,
                r.persona,
                cell(&dev),
                loc,
                size,
                cell(&r.evidence.join(", ")),
                cell(&r.note)
            ));
        }
        lines.push(String::new());
    }

    let has_walk = !report.walkthrough.is_empty();
    if has_walk {
        lines.push("## Walkthrough".into());
        lines.push(String::new());
        let yes = report
            .walkthrough
            .iter()
            .filter(|w| w.goal == "yes")
            .count();
        let partly = report
            .walkthrough
            .iter()
            .filter(|w| w.goal == "partly")
            .count();
        let no = report.walkthrough.iter().filter(|w| w.goal == "no").count();
        lines.push(format!(
            "Goal reached: yes for {yes}, partly for {partly}, no for {no} of {} personas.",
            report.walkthrough.len()
        ));
        lines.push(String::new());
        lines.push(
            "| Persona | Device | Language | Text size | Goal reached | Actions | Score |".into(),
        );
        lines.push("|---|---|---|---|---|---|---|".into());
        for w in &report.walkthrough {
            let (dev, loc, size) = persona_device_info(by_id.get(w.persona.as_str()).copied());
            let act = w.actions.map(|x| format!("{x}")).unwrap_or_default();
            let sc = w.score.map(|x| format!("{x}")).unwrap_or_default();
            lines.push(format!(
                "| {} | {} | {} | {} | {} | {} | {} |",
                w.persona,
                cell(&dev),
                loc,
                size,
                if w.goal.is_empty() { "?" } else { &w.goal },
                act,
                sc
            ));
        }
        lines.push(String::new());
    }

    if reproduced || has_walk {
        lines.push(if reproduced {
            "## Everything else the agents reported".into()
        } else {
            "## Issues".into()
        });
        lines.push(String::new());
        if report.findings_count == 0 {
            lines.push(if reproduced {
                "Nothing else.".into()
            } else {
                "No issues reported.".into()
            });
            return lines.join("\n") + "\n";
        }
    }

    let mut head = format!(
        "{} reports from {} personas",
        report.findings_count, report.personas_count
    );
    if let Some(avg) = report.average_score {
        head.push_str(&format!(", average score {avg:.1}/10"));
    }
    head.push('.');
    lines.push(head);
    lines.push(String::new());
    lines.push("| Severity | Issue | Personas | Screen |".into());
    lines.push("|---|---|---|---|".into());
    for g in &report.grouped_issues {
        lines.push(format!(
            "| {} | {} | {} ({}) | {} |",
            g.severity,
            cell(&g.title),
            g.personas.len(),
            g.personas.join(", "),
            cell(&g.screens.join(", "))
        ));
    }

    if include_credit {
        lines.push(String::new());
        lines.push(format!("Tested with [mobile-agent-testers]({REPO_URL})."));
    }

    lines.join("\n") + "\n"
}
