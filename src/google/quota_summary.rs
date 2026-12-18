//! Quota bucket classification, 5H/weekly window aggregation, and account pool summarization.

use super::quota_parse::{is_ignored_model, parse_models_catalog};
use super::{AccountQuotaSnapshot, AccountTier, ModelQuota, SummaryBucket, SummaryGroup};

const FIVE_HOUR_WINDOW_LIMIT_MS: i64 = 6 * 3_600_000;

/// Upstream Antigravity currently maintains three distinct quota pools:
/// `Gemini`, `Gemini Argon`, and `Claude 5.5 / GPT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuotaBucket {
    Gemini,
    Argon,
    ClaudeGpt,
}

impl QuotaBucket {
    fn default_label(self) -> &'static str {
        match self {
            Self::Gemini => "Gemini",
            Self::Argon => "Gemini Argon",
            Self::ClaudeGpt => "Claude / GPT",
        }
    }
}

fn classify_bucket(name: &str) -> Option<QuotaBucket> {
    let lower = name.trim().to_lowercase();
    if lower.contains("argon") {
        Some(QuotaBucket::Argon)
    } else if lower.contains("gemini") || lower.contains("imagen") {
        Some(QuotaBucket::Gemini)
    } else if lower.contains("claude")
        || lower.contains("opus")
        || lower.contains("sonnet")
        || lower.contains("haiku")
        || lower.contains("gpt")
    {
        Some(QuotaBucket::ClaudeGpt)
    } else {
        None
    }
}

pub(crate) fn same_quota_bucket(a: &str, b: &str) -> bool {
    match (classify_bucket(a), classify_bucket(b)) {
        (Some(ba), Some(bb)) => ba == bb,
        _ => a == b,
    }
}

fn is_legacy_quota_model(name: &str, bucket: QuotaBucket) -> bool {
    let lower = name.trim().to_lowercase();
    if lower.contains("1.5")
        || lower.contains("1-5")
        || lower.contains("2.0")
        || lower.contains("2-0")
        || lower.contains("2.5")
        || lower.contains("2-5")
    {
        return true;
    }
    match bucket {
        QuotaBucket::Gemini => {
            lower.contains("preview")
                || lower == "gemini-3-pro"
                || lower == "gemini 3 pro"
                || lower.contains("3.6")
                || lower.contains("3-6")
                || lower.contains("3.7")
                || lower.contains("3-7")
                || lower.contains("3.5-flash-low")
                || lower.contains("3.5 flash low")
                || lower.contains("3.5-flash-extra-low")
                || lower.contains("3.5 flash extra low")
                || lower.contains("3-5-flash-low")
                || lower == "gemini-3-flash"
                || lower == "gemini 3 flash"
        }
        QuotaBucket::ClaudeGpt => {
            let old_claude = [
                "3.5", "3-5", "3.7", "3-7", "4.0", "4-0", "4.1", "4-1", "4.5", "4-5", "4.6", "4-6",
            ];
            let bad_thinking =
                (lower.contains("sonnet") || lower.contains("5.5") || lower.contains("5-5"))
                    && lower.contains("thinking");
            bad_thinking || old_claude.iter().any(|ver| lower.contains(ver))
        }
        QuotaBucket::Argon => false,
    }
}

fn is_pre_gemini3(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    ["1.5", "1-5", "2.0", "2-0", "2.5", "2-5"]
        .iter()
        .any(|ver| lower.contains(ver))
}

fn is_retired_claude(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    ["4.6", "4-6"].iter().any(|ver| lower.contains(ver))
}

fn extract_claude_versions(text: &str) -> Vec<(u32, u32)> {
    let lower = text.trim().to_lowercase();
    if !(lower.contains("claude")
        || lower.contains("opus")
        || lower.contains("sonnet")
        || lower.contains("haiku")
        || lower.contains("fable")
        || lower.contains("mythos"))
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let maj_start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < bytes.len()
                && (bytes[i] == b'.' || bytes[i] == b'-')
                && bytes[i + 1].is_ascii_digit()
            {
                let min_start = i + 1;
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if let (Ok(maj), Ok(min)) = (
                    lower[maj_start..min_start - 1].parse::<u32>(),
                    lower[min_start..i].parse::<u32>(),
                ) && (maj >= 5 || (maj == 4 && min > 6))
                    && min < 20
                    && !out.contains(&(maj, min))
                {
                    out.push((maj, min));
                }
            }
        } else {
            i += 1;
        }
    }
    out
}

fn claude_bucket_label<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut versions: Vec<(u32, u32)> = Vec::new();
    let mut has_gpt = false;
    for name in names {
        if name.to_lowercase().contains("gpt") {
            has_gpt = true;
        }
        for ver in extract_claude_versions(name) {
            if !versions.contains(&ver) {
                versions.push(ver);
            }
        }
    }
    versions.sort_by(|a, b| b.cmp(a));
    if versions.is_empty() {
        return QuotaBucket::ClaudeGpt.default_label().to_owned();
    }
    let joined = versions
        .iter()
        .map(|(maj, min)| format!("{maj}.{min}"))
        .collect::<Vec<_>>()
        .join("&");
    if has_gpt {
        format!("Claude {joined} / GPT")
    } else {
        format!("Claude {joined}")
    }
}

pub(super) fn aggregate_bucket(label: &str, items: &[&ModelQuota]) -> Option<ModelQuota> {
    let first = *items.first()?;
    let mut chosen = first;
    let mut chosen_reset: Option<String> = first.reset.clone();
    let mut weekly_rem: Option<f32> = None;
    let mut weekly_reset: Option<String> = None;
    let mut weekly_only = first.is_weekly_only;

    for &item in items {
        let lower_rem = item.remaining < chosen.remaining - f32::EPSILON;
        let same_rem_with_reset = (item.remaining - chosen.remaining).abs() <= f32::EPSILON
            && chosen_reset.is_none()
            && item.reset.is_some();
        if lower_rem || same_rem_with_reset {
            chosen = item;
            if item.reset.is_some() {
                chosen_reset = item.reset.clone();
            }
        } else if chosen_reset.is_none() && item.reset.is_some() {
            chosen_reset = item.reset.clone();
        }
        if !item.is_weekly_only {
            weekly_only = false;
        }
        if let Some(w_rem) = item.weekly_remaining {
            let replace_w = match weekly_rem {
                None => true,
                Some(prev) => {
                    w_rem < prev - f32::EPSILON
                        || ((w_rem - prev).abs() <= f32::EPSILON
                            && weekly_reset.is_none()
                            && item.weekly_reset.is_some())
                }
            };
            if replace_w {
                weekly_rem = Some(w_rem);
                if item.weekly_reset.is_some() {
                    weekly_reset = item.weekly_reset.clone();
                }
            } else if weekly_reset.is_none() && item.weekly_reset.is_some() {
                weekly_reset = item.weekly_reset.clone();
            }
        }
    }
    Some(ModelQuota {
        name: label.to_owned(),
        remaining: chosen.remaining,
        reset: chosen_reset,
        weekly_remaining: weekly_rem,
        weekly_reset,
        is_weekly_only: weekly_only,
    })
}

/// Collapses raw per-variant quotas into the three Antigravity quota pools
/// (`Gemini`, `Gemini Argon`, and `Claude 5.5 / GPT`).
pub fn summarize_quotas(models: &[ModelQuota]) -> Vec<ModelQuota> {
    let mut primary: [Vec<&ModelQuota>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut fallback: [Vec<&ModelQuota>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut others: Vec<ModelQuota> = Vec::new();

    for model in models {
        if is_ignored_model(&model.name) {
            continue;
        }
        let Some(bucket) = classify_bucket(&model.name) else {
            others.push(model.clone());
            continue;
        };
        let slot = bucket as usize;
        if is_legacy_quota_model(&model.name, bucket) {
            if !is_pre_gemini3(&model.name) {
                fallback[slot].push(model);
            }
        } else {
            primary[slot].push(model);
        }
    }

    let mut summary = Vec::new();
    for bucket in [
        QuotaBucket::Gemini,
        QuotaBucket::ClaudeGpt,
        QuotaBucket::Argon,
    ] {
        let slot = bucket as usize;
        let candidates = if !primary[slot].is_empty() {
            &primary[slot]
        } else {
            &fallback[slot]
        };
        let label = if bucket == QuotaBucket::ClaudeGpt {
            claude_bucket_label(candidates.iter().map(|q| q.name.as_str()))
        } else {
            bucket.default_label().to_owned()
        };
        if let Some(mut row) = aggregate_bucket(&label, candidates) {
            if bucket == QuotaBucket::Argon {
                // Argon has weekly quota only (no 5H rolling window).
                let w_rem = row.weekly_remaining.unwrap_or(row.remaining);
                row.remaining = w_rem;
                row.weekly_remaining = Some(w_rem);
                if row.weekly_reset.is_none() {
                    row.weekly_reset = row.reset.clone();
                }
                row.reset = row.weekly_reset.clone();
                row.is_weekly_only = true;
            }
            summary.push(row);
        }
    }
    others.sort_by(|a, b| a.name.cmp(&b.name));
    summary.extend(others);
    summary
}

fn is_argon_group(group: &SummaryGroup) -> bool {
    group.display_name.to_lowercase().contains("argon")
        || group.buckets.iter().any(|bucket| {
            bucket.bucket_id.to_lowercase().contains("argon")
                || bucket.display_name.to_lowercase().contains("argon")
        })
}

fn is_third_party_group(group: &SummaryGroup) -> bool {
    let name = group.display_name.to_lowercase();
    name.contains("claude")
        || name.contains("gpt")
        || name.contains("3p")
        || group
            .buckets
            .iter()
            .any(|bucket| bucket.bucket_id.to_lowercase().contains("3p"))
}

struct GroupWindows {
    five_hour: Option<(f32, Option<String>)>,
    weekly: Option<(f32, Option<String>)>,
}

pub(super) fn pick_min_window(
    items: impl Iterator<Item = (f32, Option<String>)>,
) -> Option<(f32, Option<String>)> {
    let mut best: Option<(f32, Option<String>)> = None;
    for (rem, reset) in items {
        best = match best {
            None => Some((rem, reset)),
            Some((b_rem, b_reset)) => {
                if rem < b_rem - f32::EPSILON {
                    Some((rem, reset.or(b_reset)))
                } else if (rem - b_rem).abs() <= f32::EPSILON
                    && b_reset.is_none()
                    && reset.is_some()
                {
                    Some((rem, reset))
                } else {
                    Some((b_rem, b_reset.or(reset)))
                }
            }
        };
    }
    best
}

fn pick_group_windows(
    groups: &[SummaryGroup],
    target: QuotaBucket,
    allow_ultra_argon_fallback: bool,
) -> Option<GroupWindows> {
    let mut matched_buckets: Vec<&SummaryBucket> = groups
        .iter()
        .filter(|group| match target {
            QuotaBucket::Argon => is_argon_group(group),
            QuotaBucket::Gemini => !is_argon_group(group) && !is_third_party_group(group),
            QuotaBucket::ClaudeGpt => !is_argon_group(group) && is_third_party_group(group),
        })
        .flat_map(|group| group.buckets.iter())
        .collect();

    if matched_buckets.is_empty() && target == QuotaBucket::Argon && allow_ultra_argon_fallback {
        matched_buckets = groups
            .iter()
            .filter(|group| !is_argon_group(group) && !is_third_party_group(group))
            .flat_map(|group| group.buckets.iter())
            .collect();
    }
    if matched_buckets.is_empty() {
        return None;
    }

    let is_5h = |b: &SummaryBucket| {
        let win = b.window.to_lowercase();
        let bid = b.bucket_id.to_lowercase();
        let dname = b.display_name.to_lowercase();
        win.contains("5h")
            || bid.contains("5h")
            || win.contains("hour")
            || bid.contains("hour")
            || dname.contains("5h")
            || dname.contains("5-hour")
            || dname.contains("five hour")
    };
    let is_weekly = |b: &SummaryBucket| {
        let win = b.window.to_lowercase();
        let bid = b.bucket_id.to_lowercase();
        let dname = b.display_name.to_lowercase();
        win.contains("week")
            || bid.contains("week")
            || win.contains("7d")
            || bid.contains("7d")
            || dname.contains("week")
    };

    let mut five_hour = pick_min_window(
        matched_buckets
            .iter()
            .filter(|b| is_5h(b))
            .map(|b| (b.remaining_fraction, b.reset_time.clone())),
    );
    let mut weekly = pick_min_window(
        matched_buckets
            .iter()
            .filter(|b| is_weekly(b))
            .map(|b| (b.remaining_fraction, b.reset_time.clone())),
    );
    if five_hour.is_none()
        && weekly.is_none()
        && let Some(first) = matched_buckets.first()
    {
        let fallback_val = (first.remaining_fraction, first.reset_time.clone());
        if target == QuotaBucket::Argon {
            weekly = Some(fallback_val);
        } else {
            five_hour = Some(fallback_val);
        }
    }
    Some(GroupWindows { five_hour, weekly })
}

/// Splits per-model `resetTime` values from `fetchAvailableModels` into
/// separate 5H (`<= 6h` from `now_ms`) and weekly (`> 6h` from `now_ms`)
/// fallback candidates so missing `resetTime` fields in
/// `retrieveUserQuotaSummary` (common on 100% buckets) can be recovered
/// without mixing 5H and weekly windows or polluting `remainingFraction`.
fn model_reset_fallbacks(items: &[&ModelQuota], now_ms: i64) -> (Option<String>, Option<String>) {
    let mut five_hour: Option<(i64, String)> = None;
    let mut weekly: Option<(i64, String)> = None;
    for item in items {
        let Some(reset) = item.reset.as_deref() else {
            continue;
        };
        let Some(reset_ms) = crate::format::parse_rfc3339(reset) else {
            continue;
        };
        let target = if reset_ms - now_ms > FIVE_HOUR_WINDOW_LIMIT_MS {
            &mut weekly
        } else {
            &mut five_hour
        };
        if target
            .as_ref()
            .is_none_or(|(best_ms, _)| reset_ms < *best_ms)
        {
            *target = Some((reset_ms, reset.to_owned()));
        }
    }
    (five_hour.map(|(_, ts)| ts), weekly.map(|(_, ts)| ts))
}

/// Resolves subscription tier and the three quota pools (`Gemini`,
/// `Gemini Argon`, `Claude 5.5 / GPT`) from `fetchAvailableModels`,
/// `retrieveUserQuotaSummary`, and `loadCodeAssist`.
pub fn build_account_quotas(
    models_body: &str,
    groups: Option<&[SummaryGroup]>,
    detected_tier: Option<AccountTier>,
) -> Result<AccountQuotaSnapshot, String> {
    build_account_quotas_at(
        models_body,
        groups,
        detected_tier,
        nsh_core::time::unix_ms() as i64,
    )
}

pub(super) fn build_account_quotas_at(
    models_body: &str,
    groups: Option<&[SummaryGroup]>,
    detected_tier: Option<AccountTier>,
    now_ms: i64,
) -> Result<AccountQuotaSnapshot, String> {
    let catalog = parse_models_catalog(models_body, true)?;
    let effective_tier = detected_tier;

    let mut primary: [Vec<ModelQuota>; 3] = Default::default();
    let mut fallback: [Vec<ModelQuota>; 3] = Default::default();
    let mut claude_primary_names: Vec<String> = Vec::new();
    let mut claude_fallback_names: Vec<String> = Vec::new();
    let mut others: Vec<ModelQuota> = Vec::new();
    let mut has_supported_claude = false;

    for item in catalog.items {
        let bucket = classify_bucket(&item.name).or_else(|| classify_bucket(&item.id));
        let Some(bucket) = bucket else {
            if let Some((remaining, reset)) = item.quota {
                others.push(ModelQuota {
                    name: item.name,
                    remaining,
                    reset,
                    weekly_remaining: None,
                    weekly_reset: None,
                    is_weekly_only: false,
                });
            }
            continue;
        };

        let is_legacy =
            is_legacy_quota_model(&item.name, bucket) || is_legacy_quota_model(&item.id, bucket);
        if bucket == QuotaBucket::ClaudeGpt {
            if !is_legacy {
                has_supported_claude = true;
                claude_primary_names.push(item.name.clone());
                claude_primary_names.push(item.id.clone());
            } else {
                claude_fallback_names.push(item.name.clone());
                claude_fallback_names.push(item.id.clone());
            }
        }

        if let Some((remaining, reset)) = item.quota {
            let entry = ModelQuota {
                name: item.name.clone(),
                remaining,
                reset,
                weekly_remaining: None,
                weekly_reset: None,
                is_weekly_only: false,
            };
            let slot = bucket as usize;
            if is_legacy {
                if !is_pre_gemini3(&item.name)
                    && !is_retired_claude(&item.name)
                    && !is_retired_claude(&item.id)
                {
                    fallback[slot].push(entry);
                }
            } else {
                primary[slot].push(entry);
            }
        }
    }

    let argon_merged_into_gemini = groups.is_some_and(|g| {
        g.iter().any(|group| {
            !is_argon_group(group)
                && !is_third_party_group(group)
                && group.description.to_lowercase().contains("argon")
        })
    });
    let allow_ultra =
        matches!(effective_tier, Some(AccountTier::Ultra)) && !argon_merged_into_gemini;
    let is_free = effective_tier == Some(AccountTier::Free);
    let has_argon = !catalog.argon_explicitly_disabled
        && (allow_ultra
            || match groups {
                Some(g) => g.iter().any(is_argon_group),
                None => !primary[QuotaBucket::Argon as usize].is_empty(),
            });

    let claude_names = if !claude_primary_names.is_empty() {
        &claude_primary_names
    } else {
        &claude_fallback_names
    };
    let claude_label = claude_bucket_label(claude_names.iter().map(String::as_str));

    let mut out = Vec::new();
    for bucket in [
        QuotaBucket::Gemini,
        QuotaBucket::ClaudeGpt,
        QuotaBucket::Argon,
    ] {
        if bucket == QuotaBucket::Argon && !has_argon {
            continue;
        }
        let slot = bucket as usize;
        let label = if bucket == QuotaBucket::ClaudeGpt {
            claude_label.as_str()
        } else {
            bucket.default_label()
        };
        let model_refs: Vec<&ModelQuota> = if !primary[slot].is_empty() {
            primary[slot].iter().collect()
        } else {
            fallback[slot].iter().collect()
        };
        let model_val = aggregate_bucket(label, &model_refs).map(|q| (q.remaining, q.reset));
        let (fallback_5h_reset, fallback_weekly_reset) = model_reset_fallbacks(&model_refs, now_ms);

        if bucket == QuotaBucket::ClaudeGpt && !has_supported_claude && model_val.is_none() {
            continue;
        }

        let group_win = groups.and_then(|g| pick_group_windows(g, bucket, allow_ultra));
        let (group_5h, group_weekly) = match group_win {
            Some(w) => (w.five_hour, w.weekly),
            None => (None, None),
        };
        let has_real_groups = groups.is_some_and(|g| !g.is_empty());

        let model_quota = || {
            model_val.clone().map(|(m_rem, m_reset)| {
                let is_weekly_window = m_reset
                    .as_deref()
                    .and_then(crate::format::parse_rfc3339)
                    .is_some_and(|reset_ms| reset_ms - now_ms > FIVE_HOUR_WINDOW_LIMIT_MS);
                if is_weekly_window {
                    ModelQuota {
                        name: label.to_owned(),
                        remaining: m_rem,
                        reset: m_reset.clone(),
                        weekly_remaining: Some(m_rem),
                        weekly_reset: m_reset,
                        is_weekly_only: true,
                    }
                } else {
                    ModelQuota {
                        name: label.to_owned(),
                        remaining: m_rem,
                        reset: m_reset,
                        weekly_remaining: None,
                        weekly_reset: None,
                        is_weekly_only: false,
                    }
                }
            })
        };

        let resolved = if is_free && bucket != QuotaBucket::Argon {
            // Free accounts use weekly quotas only (no 5H rolling window).
            let weekly = if has_real_groups {
                group_weekly.or(group_5h).or(model_val)
            } else {
                model_val
            };
            weekly.map(|(w_rem, w_reset)| {
                let w_reset = w_reset.or(fallback_weekly_reset).or(fallback_5h_reset);
                ModelQuota {
                    name: label.to_owned(),
                    remaining: w_rem,
                    reset: w_reset.clone(),
                    weekly_remaining: Some(w_rem),
                    weekly_reset: w_reset,
                    is_weekly_only: true,
                }
            })
        } else if bucket == QuotaBucket::Argon {
            // Argon has a weekly quota window only (no 5H window).
            let weekly = if has_real_groups {
                group_weekly.or(group_5h)
            } else {
                model_val
            }
            .or_else(|| {
                allow_ultra.then(|| {
                    groups
                        .and_then(|g| pick_group_windows(g, QuotaBucket::Gemini, false))
                        .and_then(|w| w.weekly.or(w.five_hour))
                        .unwrap_or((1.0, None))
                })
            });
            weekly.map(|(w_rem, w_reset)| {
                let w_reset = w_reset.or(fallback_weekly_reset).or(fallback_5h_reset);
                ModelQuota {
                    name: label.to_owned(),
                    remaining: w_rem,
                    reset: w_reset.clone(),
                    weekly_remaining: Some(w_rem),
                    weekly_reset: w_reset,
                    is_weekly_only: true,
                }
            })
        } else if has_real_groups {
            match (group_5h, group_weekly) {
                (Some((h_rem, h_reset)), w) => Some(ModelQuota {
                    name: label.to_owned(),
                    remaining: h_rem,
                    reset: h_reset.or(fallback_5h_reset),
                    weekly_remaining: w.as_ref().map(|(r, _)| *r),
                    weekly_reset: w.and_then(|(_, rs)| rs.or(fallback_weekly_reset)),
                    is_weekly_only: false,
                }),
                (None, Some((w_rem, w_reset))) => {
                    let w_reset = w_reset.or(fallback_weekly_reset);
                    Some(ModelQuota {
                        name: label.to_owned(),
                        remaining: w_rem,
                        reset: w_reset.clone(),
                        weekly_remaining: Some(w_rem),
                        weekly_reset: w_reset,
                        is_weekly_only: true,
                    })
                }
                (None, None) => model_quota(),
            }
        } else {
            model_quota()
        };

        if let Some(row) = resolved {
            out.push(row);
        }
    }

    others.sort_by(|a, b| a.name.cmp(&b.name));
    out.extend(others);

    Ok(AccountQuotaSnapshot {
        tier: effective_tier,
        models: out,
    })
}
