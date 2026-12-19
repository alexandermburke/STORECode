//! Reduce CLI model catalogs to the same validated choices on desktop and phone.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use store_code_core::{AgentSettings, ModelSettings};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum Provider {
    Codex,
    Claude,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum Field {
    Model,
    Effort,
    Speed,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

impl Choice {
    fn new(id: &str, label: &str) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    name: Choice,
    default: bool,
    efforts: Vec<Choice>,
    speeds: Vec<Choice>,
}

fn valid(id: &str) -> bool {
    id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-:/[]".contains(&c))
}

fn effort(id: &str) -> Option<Choice> {
    Some(Choice::new(
        id,
        match id {
            "none" => "None",
            "minimal" => "Minimal",
            "low" => "Low",
            "medium" => "Medium",
            "high" => "High",
            "xhigh" => "Extra high",
            "max" => "Max",
            "ultra" => "Ultra",
            "persistent" => "Persistent",
            _ => return None,
        },
    ))
}

fn array(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

pub fn parse(provider: Provider, data: &Value) -> Vec<Model> {
    let mut models = Vec::new();
    for item in array(data) {
        let claude = provider == Provider::Claude;
        let Some(id) = item[if claude { "value" } else { "model" }]
            .as_str()
            .filter(|id| valid(id))
        else {
            continue;
        };
        // Pin an explicit selection to the model shown, even if an alias such
        // as "opus" is remapped later. CLI default still follows the profile.
        let resolved = item["resolvedModel"]
            .as_str()
            .filter(|v| valid(v))
            .unwrap_or(id);
        let id = if claude && id != "default" {
            resolved
        } else {
            id
        };
        if item["hidden"] == true || models.iter().any(|m: &Model| m.name.id == id) {
            continue;
        }
        let label = item["displayName"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() < 100 && !s.contains(char::is_control))
            .unwrap_or(id);
        let mut speeds = Vec::new();
        let efforts = if claude {
            // Some CLI versions still advertise the retired Opus 4.8 fast tier.
            if item["supportsFastMode"] == true && !resolved.starts_with("claude-opus-4-8") {
                speeds.push(Choice::new("fast", "Fast"));
            }
            array(&item["supportedEffortLevels"])
                .filter_map(|v| effort(v.as_str()?))
                .collect()
        } else {
            for tier in array(&item["serviceTiers"]) {
                if let Some(key) = tier["id"]
                    .as_str()
                    .filter(|key| valid(key) && *key != "default")
                {
                    let label = tier["name"]
                        .as_str()
                        .filter(|s| s.len() <= 48 && !s.contains(char::is_control))
                        .unwrap_or(key);
                    let mut choice =
                        Choice::new(if key == "priority" { "fast" } else { key }, label);
                    // Display only speed estimates actually supplied for this tier.
                    if let Some(factor) = tier["description"]
                        .as_str()
                        .and_then(|s| s.split_once("x speed"))
                        .map(|(factor, _)| factor)
                        .filter(|s| {
                            s.len() <= 5 && s.parse::<f32>().is_ok_and(|n| n.is_finite() && n > 0.)
                        })
                    {
                        choice.label = format!("{label} · {factor}×");
                    }
                    speeds.push(choice);
                }
            }
            if speeds.is_empty() && array(&item["additionalSpeedTiers"]).any(|v| v == "fast") {
                speeds.push(Choice::new("fast", "Fast"));
            }
            array(&item["supportedReasoningEfforts"])
                .filter_map(|v| effort(v["reasoningEffort"].as_str()?))
                .collect()
        };
        if !speeds.is_empty() {
            speeds.insert(0, Choice::new("default", "Standard"));
        }
        models.push(Model {
            name: Choice::new(id, label),
            default: if claude {
                id == "default"
            } else {
                item["isDefault"] == true
            },
            efforts,
            speeds,
        });
    }
    models
}

#[derive(Debug, Serialize)]
pub struct Menu {
    pub provider: Provider,
    pub field: Field,
    pub selected: String,
    pub choices: Vec<Choice>,
}

#[derive(Default)]
pub struct Catalog {
    pub codex: Vec<Model>,
    pub claude: Vec<Model>,
}

impl Catalog {
    fn menu(&self, provider: Provider, field: Field, current: &ModelSettings) -> Menu {
        let models = match provider {
            Provider::Codex => &self.codex,
            Provider::Claude => &self.claude,
        };
        let model = models.iter().find(|m| {
            if current.model.is_empty() {
                m.default
            } else {
                m.name.id == current.model
            }
        });
        let mut choices = vec![Choice::new("", "CLI default")];
        let selected = match field {
            Field::Model => {
                choices.extend(
                    models
                        .iter()
                        .filter(|m| m.name.id != "default")
                        .map(|m| m.name.clone()),
                );
                &current.model
            }
            Field::Effort => {
                if let Some(m) = model {
                    choices.extend_from_slice(&m.efforts);
                }
                &current.effort
            }
            Field::Speed => {
                if let Some(m) = model {
                    choices.extend_from_slice(&m.speeds);
                }
                &current.speed
            }
        };
        Menu {
            provider,
            field,
            selected: selected.clone(),
            choices,
        }
    }

    pub fn menus(&self, settings: &AgentSettings) -> Vec<Menu> {
        let mut menus = Vec::new();
        for (provider, current) in [
            (Provider::Codex, &settings.codex),
            (Provider::Claude, &settings.claude),
        ] {
            for field in [Field::Model, Field::Effort, Field::Speed] {
                menus.push(self.menu(provider, field, current));
            }
        }
        menus
    }

    /// Only allow options advertised by this computer. Never accept CLI arguments
    /// or permission changes from the model picker.
    pub fn select(
        &self,
        settings: &mut AgentSettings,
        provider: Provider,
        field: Field,
        value: &str,
    ) -> Result<()> {
        let current = match provider {
            Provider::Codex => &mut settings.codex,
            Provider::Claude => &mut settings.claude,
        };
        let supports = |field, current: &ModelSettings, key: &str| {
            self.menu(provider, field, current)
                .choices
                .iter()
                .any(|c| c.id == key)
        };
        ensure!(
            supports(field, current, value),
            "This option is unavailable. Refresh the model list and try again."
        );
        match field {
            Field::Model => {
                current.model = value.into();
                if !supports(Field::Effort, current, &current.effort) {
                    current.effort.clear();
                }
                if !supports(Field::Speed, current, &current.speed) {
                    current.speed.clear();
                }
            }
            Field::Effort => current.effort = value.into(),
            Field::Speed => current.speed = value.into(),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pins_resolved_models_and_only_displays_advertised_speeds() {
        let claude = parse(
            Provider::Claude,
            &json!([
                {"value":"default","resolvedModel":"claude-opus-5-5"},
                {"value":"opus","resolvedModel":"claude-opus-5-5","supportsFastMode":true},
                {"value":"claude-opus-4-8","supportsFastMode":true}
            ]),
        );
        assert!(claude[0].default);
        assert_eq!(claude[1].name.id, "claude-opus-5-5");
        assert_eq!(claude[1].speeds[1].id, "fast");
        assert!(claude[2].speeds.is_empty());
        let codex = parse(
            Provider::Codex,
            &json!([{
                "model":"gpt-6.3-astra","serviceTiers":[{"id":"priority","name":"Fast","description":"2x speed, increased usage"}]
            }]),
        );
        assert_eq!(codex[0].speeds[1], Choice::new("fast", "Fast · 2×"));
    }

    #[test]
    fn menus_follow_the_model_and_reject_unlisted_values() -> Result<()> {
        let catalog = Catalog {
            claude: parse(
                Provider::Claude,
                &json!([
                    {"value":"default","supportedEffortLevels":["low","high"],"supportsFastMode":true},
                    {"value":"opus","displayName":"Opus","supportedEffortLevels":["high","max"],"supportsFastMode":true},
                    {"value":"sonnet","displayName":"Sonnet","supportedEffortLevels":["high"]},
                    {"value":"--settings"}
                ]),
            ),
            codex: parse(
                Provider::Codex,
                &json!([
                    {"model":"hidden","hidden":true},
                    {"model":"example","isDefault":true,"displayName":"Test model",
                     "supportedReasoningEfforts":[{"reasoningEffort":"xhigh"}],
                     "serviceTiers":[{"id":"priority","name":"Fast"},{"id":"ultrafast","name":"Ultrafast"}]},
                    {"model":"other","additionalSpeedTiers":["fast"]}
                ]),
            ),
        };
        let mut settings = AgentSettings::default();
        let menus = catalog.menus(&settings);
        assert_eq!(menus.len(), 6);
        assert_eq!(menus[0].choices.len(), 3);
        assert_eq!(menus[1].choices[1].label, "Extra high");
        assert_eq!(menus[2].choices[2].id, "fast");
        assert_eq!(menus[3].choices.len(), 3);
        catalog.select(&mut settings, Provider::Codex, Field::Speed, "ultrafast")?;
        catalog.select(&mut settings, Provider::Claude, Field::Model, "opus")?;
        catalog.select(&mut settings, Provider::Claude, Field::Effort, "max")?;
        catalog.select(&mut settings, Provider::Claude, Field::Speed, "fast")?;
        catalog.select(&mut settings, Provider::Claude, Field::Model, "sonnet")?;
        assert!(settings.claude.effort.is_empty() && settings.claude.speed.is_empty());
        assert_eq!(settings.codex.speed, "ultrafast");
        for (field, value) in [
            (Field::Model, "--settings"),
            (Field::Effort, "max"),
            (Field::Speed, "fast"),
        ] {
            assert!(catalog
                .select(&mut settings, Provider::Claude, field, value)
                .is_err());
        }
        assert!(catalog
            .select(&mut settings, Provider::Codex, Field::Model, "hidden")
            .is_err());
        catalog.select(&mut settings, Provider::Codex, Field::Model, "other")?;
        assert!(settings.codex.speed.is_empty());
        catalog.select(&mut settings, Provider::Codex, Field::Speed, "fast")?;
        Catalog::default().select(&mut settings, Provider::Codex, Field::Model, "")?;
        assert_eq!(settings.codex, ModelSettings::default());
        Ok(())
    }
}
