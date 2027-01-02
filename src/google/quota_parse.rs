//! Parsers for Cloud Code `fetchAvailableModels`, `loadCodeAssist`, and
//! `retrieveUserQuotaSummary` responses.

use std::collections::HashSet;

use serde_json::Value;

#[cfg(test)]
use super::ModelQuota;
use super::{AccountTier, SummaryBucket, SummaryGroup};

pub(super) struct ParsedCatalogItem {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) quota: Option<(f32, Option<String>)>,
}

pub(super) struct ParsedCatalog {
    pub(super) items: Vec<ParsedCatalogItem>,
    pub(super) argon_explicitly_disabled: bool,
}

/// Parses `fetchAvailableModels` once for both raw test assertions and quota assembly.
pub(super) fn parse_models_catalog(
    body: &str,
    enforce_official_sorts: bool,
) -> Result<ParsedCatalog, String> {
    let root: Value = serde_json::from_str(body).map_err(|e| format!("响应不是 JSON：{e}"))?;
    let models = root
        .get("models")
        .and_then(Value::as_object)
        .ok_or_else(|| "响应里没有 models".to_owned())?;
    let deprecated = root.get("deprecatedModelIds").and_then(Value::as_object);
    let official_supported_ids = if enforce_official_sorts {
        collect_official_supported_ids(&root)
    } else {
        HashSet::new()
    };

    let mut argon_explicitly_disabled = false;
    let mut items = Vec::new();
    for (id, model) in models {
        let id_lower = id.trim().to_lowercase();
        let name = model
            .get("displayName")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .unwrap_or(id);
        let name_lower = name.trim().to_lowercase();
        let is_disabled = model.get("disabled").and_then(Value::as_bool) == Some(true)
            || id_lower.contains("-disabled")
            || id_lower.ends_with("_disabled")
            || name_lower.contains("-disabled")
            || name_lower.ends_with("_disabled");
        if (id_lower.contains("argon") || name_lower.contains("argon")) && is_disabled {
            argon_explicitly_disabled = true;
        }
        if is_disabled || deprecated.is_some_and(|map| map.contains_key(id)) {
            continue;
        }
        if is_ignored_model(id) || is_ignored_model(name) {
            continue;
        }
        let quota = model.get("quotaInfo").and_then(|info| {
            let reset = info
                .get("resetTime")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let remaining = info
                .get("remainingFraction")
                .and_then(Value::as_f64)
                .or_else(|| reset.as_ref().map(|_| 0.0))? as f32;
            Some((remaining.clamp(0.0, 1.0), reset))
        });
        // Keep enabled models that explicitly report `quotaInfo` even when
        // `agentModelSorts` omits placeholder/variant keys (e.g. Argon).
        if !official_supported_ids.is_empty()
            && !official_supported_ids.contains(&id_lower)
            && quota.is_none()
        {
            continue;
        }
        items.push(ParsedCatalogItem {
            id: id.clone(),
            name: name.to_owned(),
            quota,
        });
    }
    Ok(ParsedCatalog {
        items,
        argon_explicitly_disabled,
    })
}

#[cfg(test)]
pub fn parse_quota(body: &str) -> Result<Vec<ModelQuota>, String> {
    let catalog = parse_models_catalog(body, false)?;
    let mut quotas: Vec<ModelQuota> = catalog
        .items
        .into_iter()
        .filter_map(|item| {
            let (remaining, reset) = item.quota?;
            Some(ModelQuota {
                name: item.name,
                remaining,
                reset,
                weekly_remaining: None,
                weekly_reset: None,
                is_weekly_only: false,
            })
        })
        .collect();
    quotas.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(quotas)
}

pub(super) fn is_ignored_model(name: &str) -> bool {
    let m = name.trim().to_lowercase();
    m.contains("-disabled")
        || m.ends_with("_disabled")
        || m.starts_with("chat_")
        || m.starts_with("chat ")
        || m.starts_with("tab_")
        || m.starts_with("tab ")
        || m.contains("internal")
        || m.contains("rev19")
        || m.contains("-exp")
        || m.ends_with("-agent")
        || m.ends_with(" agent")
}

/// Normalizes raw `loadCodeAssist` tier strings into [`AccountTier`].
pub fn normalize_tier(raw: &str) -> AccountTier {
    let lower = raw.trim().to_lowercase();
    if lower.contains("ultra") || lower.contains("helium") {
        AccountTier::Ultra
    } else if lower.contains("pro") || lower.contains("premium") || lower.contains("advanced") {
        AccountTier::Pro
    } else {
        AccountTier::Free
    }
}

/// Parses `/v1internal:loadCodeAssist` for project ID and subscription tier.
pub fn parse_code_assist(body: &str) -> (Option<String>, Option<AccountTier>) {
    let Ok(root) = serde_json::from_str::<Value>(body) else {
        return (None, None);
    };
    let project_id = root
        .get("cloudaicompanionProject")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    fn tier_str(value: &Value) -> Option<&str> {
        value
            .get("id")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .or_else(|| {
                value
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
            })
    }
    let raw_tier = root
        .get("paidTier")
        .and_then(tier_str)
        .or_else(|| root.get("currentTier").and_then(tier_str))
        .or_else(|| {
            root.get("allowedTiers")
                .and_then(Value::as_array)
                .and_then(|tiers| {
                    tiers
                        .iter()
                        .find(|tier| {
                            tier.get("isDefault").and_then(Value::as_bool) == Some(true)
                                || tier.get("id").and_then(Value::as_str) == Some("free-tier")
                        })
                        .and_then(tier_str)
                })
        })
        .unwrap_or("free-tier");
    (project_id, Some(normalize_tier(raw_tier)))
}

/// Parses `/v1internal:retrieveUserQuotaSummary` grouped 5h/weekly quota buckets.
pub fn parse_quota_summary(body: &str) -> Vec<SummaryGroup> {
    let Ok(root) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let Some(groups) = root.get("groups").and_then(Value::as_array) else {
        return Vec::new();
    };
    groups
        .iter()
        .filter_map(|group| {
            let display_name = group
                .get("displayName")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let description = group
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let buckets = group
                .get("buckets")
                .and_then(Value::as_array)?
                .iter()
                .filter_map(|bucket| {
                    let disabled = bucket
                        .get("disabled")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let reset_time = bucket
                        .get("resetTime")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    // Proto3 JSON omits 0.0 floats when exhausted; treat absent fraction with a
                    // reset timestamp or `disabled: true` as 0.0 so exhausted/locked buckets
                    // never vanish.
                    let fraction = bucket
                        .get("remainingFraction")
                        .and_then(Value::as_f64)
                        .or_else(|| (reset_time.is_some() || disabled).then_some(0.0))?
                        as f32;
                    Some(SummaryBucket {
                        bucket_id: bucket
                            .get("bucketId")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        window: bucket
                            .get("window")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        display_name: bucket
                            .get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        description: bucket
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        remaining_fraction: fraction.clamp(0.0, 1.0),
                        reset_time,
                        disabled,
                    })
                })
                .collect::<Vec<_>>();
            (!buckets.is_empty()).then_some(SummaryGroup {
                display_name,
                description,
                buckets,
            })
        })
        .collect()
}

fn collect_official_supported_ids(root: &Value) -> HashSet<String> {
    let mut ids = HashSet::new();
    if let Some(sorts) = root.get("agentModelSorts").and_then(Value::as_array) {
        for sort in sorts {
            if let Some(groups) = sort.get("groups").and_then(Value::as_array) {
                for group in groups {
                    if let Some(model_ids) = group.get("modelIds").and_then(Value::as_array) {
                        for id in model_ids.iter().filter_map(Value::as_str) {
                            ids.insert(id.trim().to_lowercase());
                        }
                    }
                }
            }
        }
    }
    if let Some(images) = root
        .get("imageGenerationModelIds")
        .and_then(Value::as_array)
    {
        for id in images.iter().filter_map(Value::as_str) {
            ids.insert(id.trim().to_lowercase());
        }
    }
    if let Some(tiered) = root.get("tieredModelIds").and_then(Value::as_object) {
        for values in tiered.values().filter_map(Value::as_array) {
            for id in values.iter().filter_map(Value::as_str) {
                ids.insert(id.trim().to_lowercase());
            }
        }
    }
    ids
}
