use super::*;

#[test]
fn summarizes_many_model_variants_into_core_quotas() {
    let body = r#"{
        "deprecatedModelIds": {
            "gemini-2.0-flash": {"newModelId": "gemini-3.8-flash"}
        },
        "models": {
            "chat_20706": {"displayName": "Chat", "quotaInfo": {"remainingFraction": 1.0}},
            "tab_flash_lite_preview": {"displayName": "Tab", "quotaInfo": {"remainingFraction": 1.0}},
            "rev19-uic3-1p": {"displayName": "Internal", "quotaInfo": {"remainingFraction": 1.0}},
            "gemini-2.0-flash": {"displayName": "Gemini 2.0 Flash", "quotaInfo": {"remainingFraction": 1.0}},
            "gemini-2.5-pro": {"displayName": "Gemini 2.5 Pro", "quotaInfo": {"remainingFraction": 1.0}},
            "gemini-2.5-flash": {"displayName": "Gemini 2.5 Flash", "quotaInfo": {"remainingFraction": 1.0}},
            "gemini-3.1-pro-high": {"displayName": "Gemini 3.1 Pro (High)", "quotaInfo": {"remainingFraction": 0.8, "resetTime": "2026-11-18T14:00:00Z"}},
            "gemini-3.1-pro-low": {"displayName": "Gemini 3.1 Pro (Low)", "quotaInfo": {"remainingFraction": 0.8}},
            "gemini-3.8-flash-high": {"displayName": "Gemini 3.8 Flash (High)", "quotaInfo": {"remainingFraction": 0.9}},
            "gemini-3.8-flash-medium": {"displayName": "Gemini 3.8 Flash (Medium)", "quotaInfo": {"remainingFraction": 0.9}},
            "gemini-3.8-flash-low": {"displayName": "Gemini 3.8 Flash (Low)", "quotaInfo": {"remainingFraction": 0.9}},
            "gemini-3-flash": {"displayName": "Gemini 3 Flash", "quotaInfo": {"remainingFraction": 0.5}},
            "gemini-3.1-flash-image": {"displayName": "Gemini 3.1 Flash Image", "quotaInfo": {"remainingFraction": 1.0}},
            "claude-sonnet-4-6": {"displayName": "Claude Sonnet 4.6", "quotaInfo": {"remainingFraction": 0.1, "resetTime": "2026-11-19T00:00:00Z"}},
            "claude-opus-4-6-thinking": {"displayName": "Claude Opus 4.6 (Thinking)", "quotaInfo": {"remainingFraction": 0.1}},
            "claude-sonnet-5-5": {"displayName": "Claude Sonnet 5.5", "quotaInfo": {"remainingFraction": 0.6, "resetTime": "2026-11-20T00:00:00Z"}},
            "claude-opus-5-5-high": {"displayName": "Claude Opus 5.5 (High)", "quotaInfo": {"remainingFraction": 0.6}},
            "gpt-oss-120b-medium": {"displayName": "GPT-OSS 120B (Medium)", "quotaInfo": {"remainingFraction": 0.6}},
            "disabled-one": {"displayName": "Disabled", "disabled": true, "quotaInfo": {"remainingFraction": 0.0}}
        }
    }"#;
    let parsed = parse_quota(body).expect("parse");
    let summary = summarize_quotas(&parsed);
    let names: Vec<&str> = summary.iter().map(|q| q.name.as_str()).collect();
    assert_eq!(names, vec!["Gemini", "Claude / GPT"]);
    assert_eq!(summary[0].remaining, 0.8);
    assert_eq!(summary[0].reset.as_deref(), Some("2026-11-18T14:00:00Z"));
    assert_eq!(summary[1].remaining, 0.6);
    assert_eq!(summary[1].reset.as_deref(), Some("2026-11-20T00:00:00Z"));
}

#[test]
fn parses_tier_summary_groups_and_argon_eligibility() {
    let code_assist_ultra = r#"{"cloudaicompanionProject":"proj-1","paidTier":{"id":"g1-ultra-tier","name":"Google AI Ultra"}}"#;
    let (pid, tier) = parse_code_assist(code_assist_ultra);
    assert_eq!(pid.as_deref(), Some("proj-1"));
    assert_eq!(tier, Some(AccountTier::Ultra));

    let code_assist_pro = r#"{"paidTier":{"id":"g1-pro-tier"}}"#;
    assert_eq!(parse_code_assist(code_assist_pro).1, Some(AccountTier::Pro));

    let code_assist_free =
        r#"{"currentTier":{"id":"free-tier","name":"Antigravity Starter Quota"}}"#;
    assert_eq!(
        parse_code_assist(code_assist_free).1,
        Some(AccountTier::Free)
    );

    let summary_json = r#"{
        "groups": [
            {"displayName":"Gemini","buckets":[
                {"bucketId":"gemini-5h","window":"5h","remainingFraction":0.85,"resetTime":"2026-11-18T17:00:00Z"},
                {"bucketId":"gemini-weekly","window":"weekly","remainingFraction":0.95,"resetTime":"2026-11-24T00:00:00Z"}
            ]},
            {"displayName":"Claude and GPT","buckets":[
                {"bucketId":"3p-5h","window":"5h","remainingFraction":0.7,"resetTime":"2026-11-18T17:00:00Z"}
            ]},
            {"displayName":"Gemini 4 Argon","buckets":[
                {"bucketId":"gemini-argon-wtu-weekly","window":"weekly","remainingFraction":0.65,"resetTime":"2026-11-23T00:00:00Z"}
            ]}
        ]
    }"#;
    let groups = parse_quota_summary(summary_json);
    assert_eq!(groups.len(), 3);

    let models_json = r#"{
        "models": {
            "gemini-3.1-pro-high": {"displayName":"Gemini 3.1 Pro (High)"},
            "gemini-3.8-flash-high": {"displayName":"Gemini 3.8 Flash (High)"},
            "claude-sonnet-4-6": {"displayName":"Claude Sonnet 4.6","quotaInfo":{"remainingFraction":0.7}},
            "claude-opus-5-5-high": {"displayName":"Claude Opus 5.5 (High)","quotaInfo":{"remainingFraction":0.7}},
            "gpt-oss-120b-medium": {"displayName":"GPT-OSS 120B (Medium)","quotaInfo":{"remainingFraction":0.7}}
        }
    }"#;
    let pro_with_argon = build_account_quotas(models_json, Some(&groups), Some(AccountTier::Pro))
        .expect("pro argon");
    assert_eq!(pro_with_argon.tier, Some(AccountTier::Pro));
    let names: Vec<&str> = pro_with_argon
        .models
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    assert_eq!(names, vec!["Gemini", "Claude / GPT", "Gemini Argon"]);
    assert!((pro_with_argon.models[0].remaining - 0.85).abs() < 1e-4);
    assert_eq!(pro_with_argon.models[0].weekly_remaining, Some(0.95));
    assert!(!pro_with_argon.models[0].is_weekly_only);
    assert!((pro_with_argon.models[2].remaining - 0.65).abs() < 1e-4);
    assert!(pro_with_argon.models[2].is_weekly_only);
    assert_eq!(pro_with_argon.models[2].weekly_remaining, Some(0.65));

    let no_argon_groups = &groups[..2];
    let free_res =
        build_account_quotas(models_json, Some(no_argon_groups), Some(AccountTier::Free))
            .expect("free");
    let free_names: Vec<&str> = free_res.models.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(free_names, vec!["Gemini", "Claude / GPT"]);
    assert!(free_res.models[0].is_weekly_only);
    assert!((free_res.models[0].remaining - 0.95).abs() < 1e-4);

    let ultra_res =
        build_account_quotas(models_json, Some(no_argon_groups), Some(AccountTier::Ultra))
            .expect("ultra");
    let ultra_names: Vec<&str> = ultra_res.models.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(ultra_names, vec!["Gemini", "Claude / GPT", "Gemini Argon"]);
    assert!((ultra_res.models[2].remaining - 0.95).abs() < 1e-4);
    assert_eq!(ultra_res.models[2].weekly_remaining, Some(0.95));
    assert!(ultra_res.models[2].is_weekly_only);

    let retired_only_models = r#"{
        "models": {
            "gemini-3.1-pro-high": {"displayName":"Gemini 3.1 Pro (High)"},
            "claude-sonnet-4-6": {"displayName":"Claude Sonnet 4.6","quotaInfo":{"remainingFraction":0.7}},
            "claude-opus-4-6-thinking": {"displayName":"Claude Opus 4.6 (Thinking)","quotaInfo":{"remainingFraction":0.7}}
        }
    }"#;
    let retired_res = build_account_quotas(
        retired_only_models,
        Some(no_argon_groups),
        Some(AccountTier::Pro),
    )
    .expect("retired claude omitted");
    let retired_names: Vec<&str> = retired_res.models.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(retired_names, vec!["Gemini"]);

    let polluted_models_json = r#"{
        "models": {
            "gemini-3.1-pro-high": {
                "displayName": "Gemini 3.1 Pro (High)",
                "quotaInfo": {"remainingFraction": 0.21, "resetTime": "2026-11-26T06:00:00Z"}
            },
            "claude-opus-5-5-high": {
                "displayName": "Claude Opus 5.5 (High)",
                "quotaInfo": {"remainingFraction": 0.26, "resetTime": "2026-11-21T12:45:00Z"}
            }
        }
    }"#;
    let real_groups_json = r#"{
        "groups": [
            {"displayName":"Gemini","buckets":[
                {"bucketId":"gemini-5h","window":"5h","remainingFraction":1.0,"resetTime":"2026-11-21T17:00:00Z"},
                {"bucketId":"gemini-weekly","window":"weekly","remainingFraction":0.21,"resetTime":"2026-11-26T06:00:00Z"}
            ]},
            {"displayName":"Claude and GPT","buckets":[
                {"bucketId":"3p-5h","window":"5h","remainingFraction":0.26,"resetTime":"2026-11-21T12:45:00Z"},
                {"bucketId":"3p-weekly","window":"weekly","remainingFraction":0.63,"resetTime":"2026-11-28T07:00:00Z"}
            ]}
        ]
    }"#;
    let real_groups = parse_quota_summary(real_groups_json);
    let isolated_res = build_account_quotas(
        polluted_models_json,
        Some(&real_groups),
        Some(AccountTier::Pro),
    )
    .expect("isolated 5h vs weekly");
    assert!((isolated_res.models[0].remaining - 1.0).abs() < 1e-4);
    assert_eq!(
        isolated_res.models[0].reset.as_deref(),
        Some("2026-11-21T17:00:00Z")
    );
    assert_eq!(isolated_res.models[0].weekly_remaining, Some(0.21));
    assert_eq!(
        isolated_res.models[0].weekly_reset.as_deref(),
        Some("2026-11-26T06:00:00Z")
    );

    let reloaded = summarize_quotas(&pro_with_argon.models);
    assert_eq!(reloaded.len(), 3);
    assert_eq!(reloaded[0].name, "Gemini");
    assert!((reloaded[0].remaining - 0.85).abs() < 1e-4);
    assert_eq!(reloaded[0].weekly_remaining, Some(0.95));
    assert_eq!(reloaded[1].name, "Claude / GPT");
    assert_eq!(reloaded[2].name, "Gemini Argon");
    assert!(reloaded[2].is_weekly_only);
    assert_eq!(reloaded[2].weekly_remaining, Some(0.65));

    let legacy_persisted = vec![ModelQuota {
        name: "Claude 5.5&4.6 / GPT".to_owned(),
        remaining: 0.7,
        reset: None,
        weekly_remaining: Some(0.9),
        weekly_reset: None,
        is_weekly_only: false,
    }];
    assert_eq!(summarize_quotas(&legacy_persisted)[0].name, "Claude / GPT");

    let legacy_55_only = vec![ModelQuota {
        name: "Claude 5.5".to_owned(),
        remaining: 1.0,
        reset: None,
        weekly_remaining: Some(1.0),
        weekly_reset: None,
        is_weekly_only: false,
    }];
    assert_eq!(summarize_quotas(&legacy_55_only)[0].name, "Claude");

    let legacy_46_only = vec![ModelQuota {
        name: "Claude 4.6 / GPT".to_owned(),
        remaining: 0.7,
        reset: None,
        weekly_remaining: Some(0.9),
        weekly_reset: None,
        is_weekly_only: false,
    }];
    assert_eq!(summarize_quotas(&legacy_46_only)[0].name, "Claude / GPT");
    assert!(is_retryable_io_error(
        "经代理 http://127.0.0.1:7890 请求失败：io: unexpected end of file"
    ));
}

#[test]
fn merged_argon_in_gemini_description_keeps_gemini_pool() {
    let merged_summary_json = r#"{
        "groups": [
            {
                "displayName": "Gemini Models",
                "description": "Models within this group: Gemini 4 Neon, Gemini 4 Carbon, Gemini 4 Argon, Gemini 4 Hydrogen, Gemini 3.8 Flash",
                "buckets": [
                    {"bucketId":"gemini-weekly","window":"weekly","remainingFraction":0.98,"resetTime":"2026-12-01T04:24:55Z"},
                    {"bucketId":"gemini-5h","window":"5h","remainingFraction":0.97,"resetTime":"2026-11-24T09:24:55Z"}
                ]
            },
            {
                "displayName": "Claude and GPT models",
                "description": "Models within this group: Claude Opus 5.5, Claude Sonnet 5.5, GPT-OSS 120B",
                "buckets": [
                    {"bucketId":"3p-weekly","window":"weekly","remainingFraction":1.0},
                    {"bucketId":"3p-5h","window":"5h","remainingFraction":1.0}
                ]
            }
        ]
    }"#;
    let models_json = r#"{
        "models": {
            "gemini-4-hydrogen-high": {"displayName":"Gemini 4 Hydrogen (High)","quotaInfo":{"remainingFraction":0.96,"resetTime":"2026-11-24T09:24:55Z"}},
            "gemini-4-argon-high": {"displayName":"Gemini 4 Argon (High)","quotaInfo":{"remainingFraction":0.96,"resetTime":"2026-11-24T09:24:55Z"}},
            "claude-opus-5-5-high": {"displayName":"Claude Opus 5.5 (High)","quotaInfo":{"remainingFraction":0.30,"resetTime":"2026-11-25T15:45:58Z"}},
            "gpt-oss-120b-medium": {"displayName":"GPT-OSS 120B (Medium)","quotaInfo":{"remainingFraction":0.30,"resetTime":"2026-11-25T15:45:58Z"}}
        }
    }"#;
    let groups = parse_quota_summary(merged_summary_json);
    for tier in [AccountTier::Pro, AccountTier::Ultra] {
        let res = build_account_quotas(models_json, Some(&groups), Some(tier)).expect("merged");
        let names: Vec<&str> = res.models.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec!["Gemini", "Claude / GPT"]);
        assert!(!res.models[0].is_weekly_only);
        assert!((res.models[0].remaining - 0.97).abs() < 1e-4);
        assert_eq!(res.models[0].weekly_remaining, Some(0.98));
    }
}

#[test]
fn summary_omits_reset_time_at_100_percent_falls_back_to_matching_model_reset_window() {
    let now_ms = crate::format::parse_rfc3339("2026-11-25T10:00:00Z").expect("now");
    let summary_json = r#"{
        "groups": [
            {
                "displayName": "Gemini Models",
                "buckets": [
                    {"bucketId":"gemini-5h","window":"5h","remainingFraction":0.84,"resetTime":"2026-11-25T12:08:00Z"},
                    {"bucketId":"gemini-weekly","window":"weekly","remainingFraction":0.88,"resetTime":"2026-12-02T01:00:00Z"}
                ]
            },
            {
                "displayName": "Claude and GPT models",
                "buckets": [
                    {"bucketId":"3p-5h","window":"5h","remainingFraction":1.0},
                    {"bucketId":"3p-weekly","window":"weekly","remainingFraction":1.0}
                ]
            }
        ]
    }"#;
    let groups = parse_quota_summary(summary_json);

    let models_both = r#"{
        "models": {
            "gemini-3.1-pro-high": {"displayName":"Gemini 3.1 Pro (High)","quotaInfo":{"remainingFraction":0.84,"resetTime":"2026-11-25T12:08:00Z"}},
            "claude-opus-5-5-high": {"displayName":"Claude Opus 5.5 (High)","quotaInfo":{"remainingFraction":0.30,"resetTime":"2026-11-25T13:00:00Z"}},
            "gpt-oss-120b-medium": {"displayName":"GPT-OSS 120B (Medium)","quotaInfo":{"remainingFraction":0.30,"resetTime":"2026-12-01T10:00:00Z"}}
        }
    }"#;
    let res = build_account_quotas_at(models_both, Some(&groups), Some(AccountTier::Pro), now_ms)
        .expect("both fallbacks");
    let claude = res
        .models
        .iter()
        .find(|m| m.name == "Claude / GPT")
        .expect("claude");
    assert!((claude.remaining - 1.0).abs() < 1e-4);
    assert_eq!(claude.reset.as_deref(), Some("2026-11-25T13:00:00Z"));
    assert_eq!(claude.weekly_remaining, Some(1.0));
    assert_eq!(claude.weekly_reset.as_deref(), Some("2026-12-01T10:00:00Z"));

    let models_weekly_only = r#"{
        "models": {
            "claude-opus-5-5-high": {"displayName":"Claude Opus 5.5 (High)","quotaInfo":{"remainingFraction":0.30,"resetTime":"2026-12-01T10:00:00Z"}}
        }
    }"#;
    let res_w = build_account_quotas_at(
        models_weekly_only,
        Some(&groups),
        Some(AccountTier::Pro),
        now_ms,
    )
    .expect("weekly fallback only");
    let claude_w = res_w
        .models
        .iter()
        .find(|m| m.name == "Claude")
        .expect("claude");
    assert_eq!(claude_w.reset, None);
    assert_eq!(
        claude_w.weekly_reset.as_deref(),
        Some("2026-12-01T10:00:00Z")
    );

    let models_5h_only = r#"{
        "models": {
            "claude-sonnet-5-5": {"displayName":"Claude Sonnet 5.5","quotaInfo":{"remainingFraction":1.0,"resetTime":"2026-11-25T14:30:00Z"}}
        }
    }"#;
    let res_5h = build_account_quotas_at(
        models_5h_only,
        Some(&groups),
        Some(AccountTier::Pro),
        now_ms,
    )
    .expect("5h fallback only");
    let claude_5h = res_5h
        .models
        .iter()
        .find(|m| m.name == "Claude")
        .expect("claude");
    assert_eq!(claude_5h.reset.as_deref(), Some("2026-11-25T14:30:00Z"));
    assert_eq!(claude_5h.weekly_reset, None);
}

#[test]
fn aggregate_bucket_and_pick_min_window_preserve_reset_across_variants() {
    let a = ModelQuota {
        name: "Claude Opus 5.5".to_owned(),
        remaining: 0.7,
        reset: None,
        weekly_remaining: Some(0.8),
        weekly_reset: None,
        is_weekly_only: false,
    };
    let b = ModelQuota {
        name: "GPT-OSS 120B".to_owned(),
        remaining: 0.9,
        reset: Some("2026-11-25T14:00:00Z".to_owned()),
        weekly_remaining: Some(0.95),
        weekly_reset: Some("2026-12-01T00:00:00Z".to_owned()),
        is_weekly_only: false,
    };
    let agg = aggregate_bucket("Claude / GPT", &[&a, &b]).expect("agg");
    assert!((agg.remaining - 0.7).abs() < 1e-4);
    assert_eq!(agg.reset.as_deref(), Some("2026-11-25T14:00:00Z"));
    assert_eq!(agg.weekly_remaining, Some(0.8));
    assert_eq!(agg.weekly_reset.as_deref(), Some("2026-12-01T00:00:00Z"));

    let picked = pick_min_window(
        [
            (0.7_f32, None),
            (0.9_f32, Some("2026-11-25T14:00:00Z".to_owned())),
        ]
        .into_iter(),
    )
    .expect("picked");
    assert!((picked.0 - 0.7).abs() < 1e-4);
    assert_eq!(picked.1.as_deref(), Some("2026-11-25T14:00:00Z"));
}

#[test]
fn disabled_5h_bucket_with_exhausted_weekly_clamps_to_zero_without_5h_fallback() {
    let now_ms = crate::format::parse_rfc3339("2026-11-25T10:00:00Z").expect("now");
    let summary_json = r#"{
        "groups": [
            {
                "displayName": "Claude and GPT models",
                "buckets": [
                    {"bucketId":"3p-5h","window":"5h","remainingFraction":1.0,"disabled":true},
                    {"bucketId":"3p-weekly","window":"weekly","resetTime":"2026-12-01T10:00:00Z"}
                ]
            }
        ]
    }"#;
    let groups = parse_quota_summary(summary_json);
    assert_eq!(groups.len(), 1);
    assert!(groups[0].buckets[0].disabled);
    assert_eq!(groups[0].buckets[1].remaining_fraction, 0.0);

    let models_json = r#"{
        "models": {
            "claude-opus-5-5-high": {
                "displayName": "Claude Opus 5.5 (High)",
                "quotaInfo": {"remainingFraction": 1.0, "resetTime": "2026-11-25T14:00:00Z"}
            }
        }
    }"#;
    let res = build_account_quotas_at(models_json, Some(&groups), Some(AccountTier::Pro), now_ms)
        .expect("disabled 5h clamped");
    assert_eq!(res.models.len(), 1);
    assert_eq!(res.models[0].name, "Claude");
    assert_eq!(res.models[0].remaining, 0.0);
    assert_eq!(res.models[0].reset.as_deref(), Some("2026-12-01T10:00:00Z"));
    assert_eq!(res.models[0].weekly_remaining, Some(0.0));
    assert_eq!(
        res.models[0].weekly_reset.as_deref(),
        Some("2026-12-01T10:00:00Z")
    );
}

#[test]
fn summary_incomplete_detection_and_group_merge_fill_missing_pools_and_windows() {
    let models_json = r#"{
        "models": {
            "gemini-3.8-flash-high": {"displayName":"Gemini 3.8 Flash (High)"},
            "claude-sonnet-5-5": {"displayName":"Claude Sonnet 5.5"}
        }
    }"#;
    let partial_daily = parse_quota_summary(
        r#"{
            "groups": [
                {
                    "displayName": "Claude and GPT models",
                    "buckets": [
                        {"bucketId":"3p-5h","window":"5h","remainingFraction":1.0,"resetTime":"2026-11-25T15:00:00Z"}
                    ]
                }
            ]
        }"#,
    );
    assert!(summary_is_incomplete(
        &partial_daily,
        models_json,
        Some(AccountTier::Pro)
    ));

    let prod_full = parse_quota_summary(
        r#"{
            "groups": [
                {
                    "displayName": "Gemini Models",
                    "buckets": [
                        {"bucketId":"gemini-5h","window":"5h","remainingFraction":0.9,"resetTime":"2026-11-25T14:00:00Z"},
                        {"bucketId":"gemini-weekly","window":"weekly","remainingFraction":0.8,"resetTime":"2026-12-01T10:00:00Z"}
                    ]
                },
                {
                    "displayName": "Claude and GPT models",
                    "buckets": [
                        {"bucketId":"3p-5h","window":"5h","remainingFraction":0.4},
                        {"bucketId":"3p-weekly","window":"weekly","remainingFraction":0.7,"resetTime":"2026-12-02T10:00:00Z"}
                    ]
                }
            ]
        }"#,
    );
    assert!(!summary_is_incomplete(
        &prod_full,
        models_json,
        Some(AccountTier::Pro)
    ));

    let merged = merge_summary_groups(partial_daily, prod_full);
    assert!(!summary_is_incomplete(
        &merged,
        models_json,
        Some(AccountTier::Pro)
    ));
    let built = build_account_quotas(models_json, Some(&merged), Some(AccountTier::Pro))
        .expect("merged quotas");
    assert_eq!(built.models.len(), 2);
    assert_eq!(built.models[0].name, "Gemini");
    assert!((built.models[0].remaining - 0.9).abs() < 1e-4);
    assert_eq!(built.models[0].weekly_remaining, Some(0.8));
    // Existing daily 3p-5h value (1.0) is preserved while missing 3p-weekly (0.7) is backfilled.
    assert_eq!(built.models[1].name, "Claude");
    assert!((built.models[1].remaining - 1.0).abs() < 1e-4);
    assert_eq!(built.models[1].weekly_remaining, Some(0.7));
    assert_eq!(
        built.models[1].weekly_reset.as_deref(),
        Some("2026-12-02T10:00:00Z")
    );
}
