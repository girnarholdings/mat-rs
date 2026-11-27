use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const COLOR_FILTERS: &[&str] = &["protanopia", "deuteranopia", "tritanopia"];
pub const NETWORK_CONDITIONS: &[&str] = &["slow", "flaky"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Android,
    Ios,
    Web,
}

impl Platform {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
            Self::Web => "web",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "android" => Ok(Self::Android),
            "ios" => Ok(Self::Ios),
            "web" => Ok(Self::Web),
            other => bail!("unknown platform: {other:?} (expected android, ios, or web)"),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeviceConfig {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub android_api: Option<u32>,
    #[serde(default)]
    pub font_scale: Option<f64>,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub increase_contrast: Option<bool>,
    #[serde(default)]
    pub reduce_motion: Option<bool>,
    #[serde(default)]
    pub color_filter: Option<String>,
    #[serde(default)]
    pub network: Option<String>,
    #[serde(default)]
    pub simulator: Option<String>,
    #[serde(default)]
    pub ios: Option<u32>,
    #[serde(default)]
    pub text_size: Option<String>,
    #[serde(default)]
    pub emulate: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Persona {
    pub id: String,
    pub platform: Platform,
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub geo: Option<[f64; 2]>,
    #[serde(default)]
    pub device: DeviceConfig,
}

pub fn load_personas(path: &Path) -> Result<Vec<Persona>> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read personas file {}", path.display()))?;
    let personas: Vec<Persona> = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse JSON in {}", path.display()))?;
    validate_personas(&personas)?;
    Ok(personas)
}

pub fn validate_personas(personas: &[Persona]) -> Result<()> {
    let mut seen = HashSet::new();
    for p in personas {
        if p.id.trim().is_empty() {
            bail!("persona id must not be empty");
        }
        if !seen.insert(p.id.as_str()) {
            bail!("duplicate persona id: {}", p.id);
        }
        if let Some([lat, lon]) = p.geo
            && (!(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon))
        {
            bail!(
                "invalid geo coordinates [{lat}, {lon}] for persona {}",
                p.id
            );
        }
        if let Some(cf) = p.device.color_filter.as_deref()
            && !cf.is_empty()
            && !COLOR_FILTERS.contains(&cf)
        {
            bail!(
                "unknown color_filter for {}: {cf:?} (expected one of: {})",
                p.id,
                COLOR_FILTERS.join(", ")
            );
        }
        if let Some(net) = p.device.network.as_deref()
            && !net.is_empty()
        {
            if p.platform != Platform::Android {
                bail!(
                    "network is Android-only for now (persona {} is {})",
                    p.id,
                    p.platform.as_str()
                );
            }
            if !NETWORK_CONDITIONS.contains(&net) {
                bail!(
                    "unknown network for {}: {net:?} (expected one of: {})",
                    p.id,
                    NETWORK_CONDITIONS.join(", ")
                );
            }
        }
    }
    Ok(())
}

/// Builds a GitHub Actions / local matrix array matching `scripts/matrix.py`.
pub fn build_matrix(
    personas: &[Persona],
    platform: &Platform,
    requested: &str,
) -> Result<Vec<Value>> {
    let by_id: HashMap<&str, &Persona> = personas.iter().map(|p| (p.id.as_str(), p)).collect();
    let tokens: Vec<String> = requested
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let wanted: Vec<&Persona> = if tokens.is_empty() || tokens == ["none"] {
        Vec::new()
    } else if tokens == ["all"] {
        personas
            .iter()
            .filter(|p| &p.platform == platform)
            .collect()
    } else {
        let mut missing = Vec::new();
        let mut wrong_platform = Vec::new();
        let mut selected = Vec::new();
        for id in &tokens {
            match by_id.get(id.as_str()) {
                None => missing.push(id.clone()),
                Some(p) => {
                    if &p.platform != platform {
                        wrong_platform.push(id.clone());
                    } else {
                        selected.push(*p);
                    }
                }
            }
        }
        if !missing.is_empty() {
            bail!("Unknown personas: {missing:?}");
        }
        if !wrong_platform.is_empty() {
            bail!(
                "Not {} personas: {wrong_platform:?}. Put them in the other platform's list.",
                platform.as_str()
            );
        }
        selected
    };

    let mut rows = Vec::with_capacity(wanted.len());
    for p in wanted {
        let d = &p.device;
        let geo = p.geo.unwrap_or([48.8566, 2.3522]);
        let mut row = Map::new();
        row.insert("persona".into(), json!(p.id));
        row.insert("theme".into(), json!(d.theme.as_deref().unwrap_or("light")));
        row.insert(
            "locale".into(),
            json!(p.locale.as_deref().unwrap_or("en-US")),
        );
        row.insert("geo".into(), json!(format!("{},{}", geo[0], geo[1])));
        row.insert(
            "increase_contrast".into(),
            json!(if d.increase_contrast.unwrap_or(false) {
                "true"
            } else {
                "false"
            }),
        );
        row.insert(
            "color_filter".into(),
            json!(d.color_filter.as_deref().unwrap_or("")),
        );

        match platform {
            Platform::Web => {
                let emulate = d.emulate.as_deref().unwrap_or("iPhone 15");
                row.insert("emulate".into(), json!(emulate));
                row.insert("device".into(), json!(d.name.as_deref().unwrap_or(emulate)));
                row.insert(
                    "reduce_motion".into(),
                    json!(if d.reduce_motion.unwrap_or(false) {
                        "true"
                    } else {
                        "false"
                    }),
                );
            }
            Platform::Ios => {
                row.insert(
                    "simulator".into(),
                    json!(d.simulator.as_deref().unwrap_or("iPhone 16")),
                );
                row.insert("ios".into(), json!(d.ios.unwrap_or(18).to_string()));
                row.insert(
                    "text_size".into(),
                    json!(d.text_size.as_deref().unwrap_or("large")),
                );
                row.insert(
                    "reduce_motion".into(),
                    json!(if d.reduce_motion.unwrap_or(false) {
                        "true"
                    } else {
                        "false"
                    }),
                );
            }
            Platform::Android => {
                row.insert(
                    "profile".into(),
                    json!(d.profile.as_deref().unwrap_or("pixel_6")),
                );
                row.insert("api".into(), json!(d.android_api.unwrap_or(34)));
                let font_scale = d.font_scale.unwrap_or(1.0);
                let font_str = if font_scale.fract() == 0.0 {
                    format!("{font_scale:.1}")
                } else {
                    font_scale.to_string()
                };
                row.insert("font_scale".into(), json!(font_str));
                row.insert(
                    "device".into(),
                    json!(d.name.as_deref().unwrap_or("Pixel 6, Android 14")),
                );
                row.insert("network".into(), json!(d.network.as_deref().unwrap_or("")));
            }
        }
        rows.push(Value::Object(row));
    }

    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_wrong_platform_network() {
        let p = Persona {
            id: "bad".into(),
            platform: Platform::Ios,
            profile: String::new(),
            goal: String::new(),
            locale: Some("en-US".into()),
            geo: None,
            device: DeviceConfig {
                network: Some("flaky".into()),
                ..Default::default()
            },
        };
        assert!(validate_personas(&[p]).is_err());
    }

    #[test]
    fn rejects_unknown_color_filter() {
        let p = Persona {
            id: "bad".into(),
            platform: Platform::Android,
            profile: String::new(),
            goal: String::new(),
            locale: None,
            geo: None,
            device: DeviceConfig {
                color_filter: Some("monochrome".into()),
                ..Default::default()
            },
        };
        assert!(validate_personas(&[p]).is_err());
    }
}
