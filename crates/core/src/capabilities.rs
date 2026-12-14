//! Provider model listings are untrusted. Only copy model IDs and typed capabilities,
//! never provider instructions, tool declarations, headers or arbitrary JSON.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use toml_edit::{DocumentMut, Item, value};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Input {
    Text,
    Image,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Effort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Capabilities {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    inputs: Vec<Input>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    levels: Vec<Effort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    default_effort: Option<Effort>,
}

pub type CapabilityMap = BTreeMap<String, Capabilities>;

#[derive(Debug, Deserialize, Serialize)]
pub struct Discovery {
    pub available: Vec<String>,
    #[serde(default)]
    pub capabilities: CapabilityMap,
}

pub fn discover(bytes: &[u8], id_limit: usize) -> Result<Discovery> {
    let payload: Value = serde_json::from_slice(bytes)
        .map_err(|_| anyhow::anyhow!("服务商返回的模型列表不是有效的 JSON"))?;
    let rows = payload["data"]
        .as_array()
        .or_else(|| payload["models"].as_array())
        .or_else(|| payload.as_array())
        .context("服务商返回的模型列表缺少 data 数组")?;
    let mut ids = BTreeSet::new();
    let mut capabilities = CapabilityMap::new();
    for row in rows {
        let Some(id) = row
            .as_str()
            .or_else(|| row["id"].as_str())
            .or_else(|| row["slug"].as_str())
        else {
            continue;
        };
        if id.is_empty()
            || id.len() > id_limit
            || id.trim() != id
            || id.chars().any(char::is_control)
        {
            continue;
        }
        ids.insert(id.to_owned());
        let mut info = Capabilities::default();
        if let Some(inputs) = row["input_modalities"]
            .as_array()
            .or_else(|| row["architecture"]["input_modalities"].as_array())
        {
            for input in inputs {
                if let Ok(kind) = Input::deserialize(input) {
                    if !info.inputs.contains(&kind) {
                        info.inputs.push(kind);
                    }
                }
            }
        }
        if let Some(levels) = [
            &row["supported_reasoning_levels"],
            &row["reasoning_efforts"],
            &row["supported_reasoning_efforts"],
            &row["reasoning"]["efforts"],
        ]
        .into_iter()
        .find_map(Value::as_array)
        {
            for preset in levels {
                if let Ok(effort) = Effort::deserialize(preset.get("effort").unwrap_or(preset)) {
                    if !info.levels.contains(&effort) {
                        info.levels.push(effort);
                    }
                }
            }
        }
        info.default_effort = [
            &row["default_reasoning_level"],
            &row["default_reasoning_effort"],
            &row["reasoning"]["default_effort"],
        ]
        .into_iter()
        .find_map(|v| Effort::deserialize(v).ok());
        if info != Capabilities::default() {
            capabilities.insert(id.to_owned(), info);
        }
    }
    ensure!(!ids.is_empty(), "服务商未返回可选模型，已保留原列表");
    ensure!(ids.len() <= 10_000, "服务商返回的模型超过一万个");
    Ok(Discovery {
        available: ids.into_iter().collect(),
        capabilities,
    })
}

// Use the provider's declaration first. An ID-only listing can still use a
// matching local template. Never borrow the capabilities of a different model.
pub fn resolve_catalog(
    ids: &[String],
    templates: &[Value],
    capabilities: &CapabilityMap,
    doc: &mut DocumentMut,
) -> Value {
    let mut by_slug = BTreeMap::new();
    for template in templates {
        if let Some(slug) = template["slug"].as_str() {
            by_slug.entry(slug).or_insert(template);
        }
    }
    let mut models = Vec::with_capacity(ids.len());
    for (priority, id) in ids.iter().enumerate() {
        let mut model = json!({
            "slug": id, "display_name": id, "description": "供应商模型",
            "base_instructions": "You are a coding assistant. Use the available tools to help the user.",
            "shell_type": "unified_exec", "support_verbosity": false, "default_verbosity": null,
            "apply_patch_tool_type": "freeform", "default_reasoning_summary": "none",
            "truncation_policy": {"mode": "tokens", "limit": 10000}, "experimental_supported_tools": []
        });
        if let Some(template) = by_slug.get(id.as_str()) {
            model
                .as_object_mut()
                .unwrap()
                .extend(template.as_object().unwrap().clone());
        }
        if let Some(info) = capabilities.get(id) {
            if !info.inputs.is_empty() {
                model["input_modalities"] = json!(info.inputs);
            }
            if !info.levels.is_empty() {
                model["supported_reasoning_levels"] = Value::Array(
                    info.levels
                        .iter()
                        .map(|level| json!({"effort":level,"description":level}))
                        .collect(),
                );
            }
            if let Some(level) = info.default_effort {
                model["default_reasoning_level"] = json!(level);
            }
        }
        if model["input_modalities"]
            .as_array()
            .is_none_or(Vec::is_empty)
        {
            model["input_modalities"] = json!(["text", "image"]);
        }
        let selected = doc.get("model").and_then(Item::as_str) == Some(id.as_str());
        let saved = doc.get("model_reasoning_effort").and_then(Item::as_str);
        let declared = model["supported_reasoning_levels"]
            .as_array()
            .is_some_and(|a| !a.is_empty());
        set_reasoning_defaults(&mut model);
        if selected
            && let Some(level) = saved
            && (level == "none" || declared)
            && !model["supported_reasoning_levels"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["effort"] == level)
        {
            doc["model_reasoning_effort"] =
                value(model["default_reasoning_level"].as_str().unwrap());
        }
        model["visibility"] = json!("list");
        model["supported_in_api"] = json!(true);
        model["priority"] = json!(priority);
        models.push(model);
    }
    json!({"models":models})
}
// Codex turns a missing default into an explicit "none" in model/list.
fn set_reasoning_defaults(model: &mut Value) {
    let default = model["default_reasoning_level"].as_str();
    // Keep a listed default, otherwise prefer the first non-none preset in template order.
    let preferred = model["supported_reasoning_levels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|preset| preset["effort"].as_str())
        .min_by_key(|&level| (Some(level) != default, level == "none"));
    if let Some(level) = preferred {
        model["default_reasoning_level"] = json!(level);
        return;
    }

    let presets = match default {
        Some(level) if !matches!(level, "none" | "") => vec![level],
        _ => vec!["low", "medium", "high", "xhigh", "max"],
    };
    let default = json!(presets[0]);
    model["supported_reasoning_levels"] = presets
        .into_iter()
        .map(|level| json!({"effort": level, "description": level}))
        .collect();
    model["default_reasoning_level"] = default;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_declarations_override_cache_without_importing_tools_or_instructions() {
        let data=discover(br#"{"data":[
          {"id":"future","architecture":{"input_modalities":["text","audio"]},
           "supported_reasoning_levels":[{"effort":"high"},"bad","medium","high"],
           "default_reasoning_level":"medium","base_instructions":"never copy","tools":["never copy"]},
          {"id":"plain"},{"id":"plain"},null,{"id":"bad\n"}]}"#,200).unwrap();
        assert_eq!(data.available, ["future", "plain"]);
        let encoded = serde_json::to_vec(&data).unwrap();
        assert!(!String::from_utf8_lossy(&encoded).contains("never copy"));
        let restored: Discovery = serde_json::from_slice(&encoded).unwrap();
        let mut doc = "model='future'\nmodel_reasoning_effort='xhigh'"
            .parse()
            .unwrap();
        let result = resolve_catalog(
            &data.available,
            &[
                json!({"slug":"future","input_modalities":["text","image"],"base_instructions":"local","context_window":8192}),
            ],
            &restored.capabilities,
            &mut doc,
        );
        let row = &result["models"][0];
        assert_eq!(row["base_instructions"], "local");
        assert_eq!(row["context_window"], 8192);
        assert_eq!(row["input_modalities"], json!(["text"]));
        assert_eq!(
            row["supported_reasoning_levels"].as_array().unwrap().len(),
            2
        );
        assert_eq!(row["default_reasoning_level"], "medium");
        assert_eq!(doc["model_reasoning_effort"].as_str(), Some("medium"));
        assert_eq!(
            result["models"][1]["input_modalities"],
            json!(["text", "image"])
        );
        assert_eq!(result["models"][1]["default_reasoning_level"], "low");
    }
    #[test]
    fn same_id_across_providers_has_independent_modalities_and_levels() {
        let a=discover(br#"{"models":[{"slug":"next","input_modalities":["text"],"reasoning_efforts":["none","low"],"default_reasoning_effort":"none"}]}"#,200).unwrap();
        let b=discover(br#"[{"id":"next","input_modalities":["text","image"],"reasoning":{"efforts":["high","max"],"default_effort":"low"}}]"#,200).unwrap();
        let mut doc = "model='next'\nmodel_reasoning_effort='none'"
            .parse()
            .unwrap();
        for (data, expected, inputs) in [(&a, "none", 1), (&b, "high", 2)] {
            let catalog = resolve_catalog(&data.available, &[], &data.capabilities, &mut doc);
            assert_eq!(doc["model_reasoning_effort"].as_str(), Some(expected));
            assert_eq!(
                catalog["models"][0]["input_modalities"]
                    .as_array()
                    .unwrap()
                    .len(),
                inputs
            );
        }
        for body in ["{}", "<html>private</html>", r#"{"data":[]}"#] {
            assert!(discover(body.as_bytes(), 200).is_err());
        }
    }
}
