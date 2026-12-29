use super::http::{
    MAX_CACHED_AGENTS, PROXY_PROBE_URL, cached_agent, cached_agent_count, is_retryable_io_error,
    probe_proxy_url, request,
};
use super::oauth::{
    TOKEN_URL, USER_AGENT, USERINFO_URL, parse_email, parse_tokens_body, sanitize_oauth_error,
};
use super::quota_parse::{parse_code_assist, parse_quota, parse_quota_summary};
use super::quota_summary::{
    aggregate_bucket, build_account_quotas, build_account_quotas_at, pick_min_window,
};
use super::*;
use crate::launch::ProxyConfig;

#[test]
fn builds_the_authorization_url() {
    let url = auth_url("http://127.0.0.1:8080/oauth-callback", "abc");
    assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
    assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8080%2Foauth-callback"));
    assert!(url.contains("access_type=offline"));
    assert!(url.contains("state=abc"));
}

#[test]
fn reads_the_callback_and_oauth_errors() {
    assert_eq!(
        callback_query("GET /oauth-callback?state=xyz&code=4%2F0Abc HTTP/1.1"),
        Some(OAuthCallback::Code {
            code: "4/0Abc".to_owned(),
            state: Some("xyz".to_owned()),
        })
    );
    assert_eq!(
        callback_query("GET /oauth-callback?error=access_denied&state=xyz HTTP/1.1"),
        Some(OAuthCallback::Error {
            error: "access_denied".to_owned(),
            state: Some("xyz".to_owned()),
        })
    );
    assert_eq!(
        callback_query("GET /oauth-callback?error=access_denied HTTP/1.1"),
        Some(OAuthCallback::Error {
            error: "access_denied".to_owned(),
            state: None,
        })
    );
    assert_eq!(
        callback_query("GET /oauth-callback?flag&code=abc&state=xyz HTTP/1.1"),
        Some(OAuthCallback::Code {
            code: "abc".to_owned(),
            state: Some("xyz".to_owned()),
        })
    );
    assert_eq!(callback_query("GET /favicon.ico HTTP/1.1"), None);
    assert_eq!(
        callback_query("GET /oauth-callback?state=xyz HTTP/1.1"),
        None
    );
}

#[test]
fn reads_tokens_from_a_json_array_or_plain_text() {
    let json = r#"[{"refresh_token":"1//0gAAA"},{"refresh_token":"1//0gBBB"},{"refresh_token":"1//0gAAA"}]"#;
    assert_eq!(parse_tokens(json), vec!["1//0gAAA", "1//0gBBB"]);
    let text = "first 1//0gCCCCCCCCCCCCCCCCCCCCCCC then 1//0gDDDDDDDDDDDDDDDDDDDDDDD";
    assert_eq!(
        parse_tokens(text),
        vec![
            "1//0gCCCCCCCCCCCCCCCCCCCCCCC",
            "1//0gDDDDDDDDDDDDDDDDDDDDDDD"
        ]
    );
    assert!(parse_tokens("nothing here").is_empty());
}

#[test]
fn reads_quotas_and_drops_models_without_one() {
    let body = r#"{
        "models": {
            "MODEL_PLACEHOLDER_M35": {
                "displayName": "Claude Sonnet",
                "quotaInfo": {"remainingFraction": 0.78, "resetTime": "2026-11-14T14:00:00Z"}
            },
            "MODEL_PLACEHOLDER_M318": {"displayName": "Gemini Pro"},
            "no_name": {"quotaInfo": {"remainingFraction": 0.5}}
        }
    }"#;
    let quotas = parse_quota(body).expect("quotas");
    assert_eq!(quotas.len(), 2);
    assert_eq!(quotas[0].name, "Claude Sonnet");
    assert_eq!(quotas[0].remaining, 0.78);
    assert_eq!(quotas[0].reset.as_deref(), Some("2026-11-14T14:00:00Z"));
    assert_eq!(quotas[1].name, "no_name");
    assert_eq!(quotas[1].reset, None);
}

#[test]
fn reads_a_token_response_and_an_error() {
    let tokens = parse_tokens_body(
        r#"{"access_token":"ya29.x","expires_in":3600,"refresh_token":"1//0gA"}"#,
    )
    .expect("tokens");
    assert_eq!(tokens.access_token, "ya29.x");
    assert_eq!(tokens.refresh_token.as_deref(), Some("1//0gA"));
    assert!(parse_tokens_body(r#"{"error":"invalid_grant"}"#).is_err());
    assert!(parse_tokens_body("not json").is_err());
}

#[test]
fn reads_an_email() {
    assert_eq!(parse_email(r#"{"email":"a@b.c"}"#), Ok("a@b.c".to_owned()));
    assert!(parse_email("{}").is_err());
}

#[test]
fn parses_all_antigravity_manager_import_shapes_and_exports_json() {
    let array = r#"[{"email":"u1@gmail.com","refresh_token":"1//token_one"},{"name":"u2@gmail.com","token":{"refresh_token":"1//token_two"}},{"email":"dup","refresh_token":"1//token_one"},{"email":"bad","refresh_token":"not_google"}]"#;
    let parsed = parse_import_entries(array).expect("array import");
    assert_eq!(
        parsed,
        vec![
            ImportEntry {
                email: Some("u1@gmail.com".to_owned()),
                refresh_token: "1//token_one".to_owned()
            },
            ImportEntry {
                email: Some("u2@gmail.com".to_owned()),
                refresh_token: "1//token_two".to_owned()
            },
        ]
    );

    let wrapped_array = r#"{"accounts":[{"email":"a@b.c","refresh_token":"1//token_a"}]}"#;
    assert_eq!(
        parse_import_entries(wrapped_array).expect("wrapped").len(),
        1
    );

    let wrapped_map = r#"{"accounts":{"id1":{"email":"b@c.d","refresh_token":"1//token_b"}}}"#;
    assert_eq!(parse_import_entries(wrapped_map).expect("map").len(), 1);

    let top_map = r#"{"k1":{"email":"c@d.e","refresh_token":"1//token_c"}}"#;
    assert_eq!(parse_import_entries(top_map).expect("top map").len(), 1);

    let single_object = "\u{feff}{\"email\":\"d@e.f\",\"refresh_token\":\"1//token_d\"}";
    assert_eq!(
        parse_import_entries(single_object).expect("single").len(),
        1
    );

    assert!(parse_import_entries("[]").is_err());
    assert!(parse_import_entries("{bad").is_err());

    let exported = format_export_json(&[ExportAccount {
        email: "u1@gmail.com".to_owned(),
        refresh_token: "1//token_one".to_owned(),
    }])
    .expect("export json");
    let reparsed = parse_import_entries(&exported).expect("round trip");
    assert_eq!(reparsed.len(), 1);
    assert_eq!(reparsed[0].email.as_deref(), Some("u1@gmail.com"));
    assert_eq!(reparsed[0].refresh_token, "1//token_one");
}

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
    assert_eq!(names, vec!["Gemini", "Claude 5.5 / GPT"]);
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
    assert_eq!(names, vec!["Gemini", "Claude 5.5 / GPT", "Gemini Argon"]);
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
    assert_eq!(free_names, vec!["Gemini", "Claude 5.5 / GPT"]);
    assert!(free_res.models[0].is_weekly_only);
    assert!((free_res.models[0].remaining - 0.95).abs() < 1e-4);

    let ultra_res =
        build_account_quotas(models_json, Some(no_argon_groups), Some(AccountTier::Ultra))
            .expect("ultra");
    let ultra_names: Vec<&str> = ultra_res.models.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(
        ultra_names,
        vec!["Gemini", "Claude 5.5 / GPT", "Gemini Argon"]
    );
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
    assert_eq!(reloaded[1].name, "Claude 5.5 / GPT");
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
    assert_eq!(
        summarize_quotas(&legacy_persisted)[0].name,
        "Claude 5.5 / GPT"
    );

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
        assert_eq!(names, vec!["Gemini", "Claude 5.5 / GPT"]);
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
        .find(|m| m.name == "Claude 5.5 / GPT")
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
        .find(|m| m.name == "Claude 5.5")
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
        .find(|m| m.name == "Claude 5.5")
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
    let agg = aggregate_bucket("Claude 5.5 / GPT", &[&a, &b]).expect("agg");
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
fn agent_cache_stays_bounded_under_distinct_proxies() {
    for port in 18000..18020 {
        let proxy_url = format!("http://127.0.0.1:{port}");
        cached_agent(Some(&proxy_url), 10).expect("agent");
    }
    assert!(
        cached_agent_count() <= MAX_CACHED_AGENTS,
        "cache grew past {MAX_CACHED_AGENTS}: {}",
        cached_agent_count()
    );
}

#[test]
fn retryable_io_error_matches_stale_tls_and_socket_drops_only() {
    for err in [
        "unexpected end of file",
        "unexpected EOF",
        "peer closed connection without sending TLS close_notify",
        "Connection reset by peer",
        "broken pipe",
        "connection aborted",
        "你的主机中的软件中止了一个已建立的连接。 (os error 10053)",
        "远程主机强迫关闭了一个现有的连接。 (os error 10054)",
        "CONNECT proxy failed: proxy server did not respond",
    ] {
        assert!(is_retryable_io_error(err), "should retry: {err}");
    }
    for err in [
        "HTTP 400 invalid_grant",
        "HTTP 401 Unauthorized",
        "invalid peer certificate",
        "connection refused",
    ] {
        assert!(!is_retryable_io_error(err), "should not retry: {err}");
    }
}

mod proxy_request_tests {
    use super::*;

    #[test]
    fn a_dead_proxy_fails_loudly() {
        let proxy = ProxyConfig {
            enabled: true,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 9,
        };
        let error = request("GET", USERINFO_URL, &[], None, &proxy).expect_err("no proxy there");
        assert!(error.contains("经代理"), "{error}");
    }

    #[test]
    fn disabled_proxy_bypasses_dead_proxy_and_connects_directly() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("address").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let mut buffer = [0_u8; 512];
            let _ = std::io::Read::read(&mut stream, &mut buffer);
            let _ = std::io::Write::write_all(
                &mut stream,
                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            );
        });
        let proxy = ProxyConfig {
            enabled: false,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 9,
        };
        let (status, body) = request(
            "GET",
            &format!("http://127.0.0.1:{port}/health"),
            &[],
            None,
            &proxy,
        )
        .expect("direct request should bypass dead proxy");
        server.join().unwrap();
        assert_eq!(status, 200);
        assert_eq!(body, "ok");
    }

    #[test]
    fn the_quota_request_tunnels_through_the_configured_proxy() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("address").port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let captured = seen.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut data = Vec::new();
            let mut buffer = [0_u8; 1024];
            while let Ok(read) = std::io::Read::read(&mut stream, &mut buffer) {
                if read == 0 {
                    break;
                }
                data.extend_from_slice(&buffer[..read]);
                if data.windows(2).any(|w| w == b"\r\n") {
                    break;
                }
            }
            *captured.lock().unwrap() = String::from_utf8_lossy(&data).to_string();
        });
        let proxy = ProxyConfig {
            enabled: true,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port,
        };
        let error = request(
            "POST",
            "https://daily-cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels",
            &[],
            Some("{}"),
            &proxy,
        )
        .expect_err("the stub proxy never answers");
        server.join().unwrap();
        let request_line = seen.lock().unwrap().clone();
        assert!(
            request_line.contains("CONNECT daily-cloudcode-pa.googleapis.com:443"),
            "{request_line}"
        );
        assert!(error.contains("经代理"), "{error}");
    }

    #[test]
    fn proxy_probe_tunnels_and_rejects_dead_proxy() {
        let dead = ProxyConfig {
            enabled: false,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 9,
        };
        assert!(probe_proxy_url(PROXY_PROBE_URL, &dead).is_err());

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("address").port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let captured = seen.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut data = Vec::new();
            let mut buffer = [0_u8; 512];
            while let Ok(read) = std::io::Read::read(&mut stream, &mut buffer) {
                if read == 0 {
                    break;
                }
                data.extend_from_slice(&buffer[..read]);
                if data.windows(2).any(|w| w == b"\r\n") {
                    break;
                }
            }
            *captured.lock().unwrap() = String::from_utf8_lossy(&data).to_string();
        });
        let proxy = ProxyConfig {
            enabled: false,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port,
        };
        assert!(probe_proxy_url(PROXY_PROBE_URL, &proxy).is_err());
        server.join().unwrap();
        let request_line = seen.lock().unwrap().clone();
        assert!(
            request_line.contains("CONNECT www.gstatic.com:443"),
            "{request_line}"
        );
    }

    #[test]
    fn request_and_probe_retry_once_after_stale_connection_drop() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("address").port();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_thread = hits.clone();
        let server = std::thread::spawn(move || {
            for idx in 0..4 {
                let (mut stream, _) = listener.accept().expect("a connection");
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let mut req_buf = Vec::new();
                let mut chunk = [0_u8; 512];
                while !req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match std::io::Read::read(&mut stream, &mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req_buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let count = hits_thread.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if idx % 2 == 0 {
                    // Simulate a stale keep-alive / abrupt proxy disconnect on the first attempt.
                    drop(stream);
                    continue;
                }
                if req_buf.starts_with(b"CONNECT ") {
                    let _ = std::io::Write::write_all(
                        &mut stream,
                        b"HTTP/1.1 200 Connection Established\r\n\r\n",
                    );
                    let _ = std::io::Write::flush(&mut stream);
                    req_buf.clear();
                    while !req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match std::io::Read::read(&mut stream, &mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => req_buf.extend_from_slice(&chunk[..n]),
                        }
                    }
                }
                let body = if count == 2 { "recovered" } else { "" };
                let status = if count == 2 {
                    "200 OK"
                } else {
                    "204 No Content"
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = std::io::Write::write_all(&mut stream, resp.as_bytes());
                let _ = std::io::Write::flush(&mut stream);
                let _ = stream.shutdown(std::net::Shutdown::Write);
                while let Ok(n) = std::io::Read::read(&mut stream, &mut chunk) {
                    if n == 0 {
                        break;
                    }
                }
            }
        });

        let proxy = ProxyConfig {
            enabled: true,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port,
        };
        let (status, body) = request("GET", "http://example.test/ok", &[], None, &proxy)
            .expect("request should recover on retry");
        assert_eq!(status, 200);
        assert_eq!(body, "recovered");

        let _latency = probe_proxy_url("http://example.test/generate_204", &proxy)
            .expect("probe should recover on retry");
        server.join().unwrap();
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 4);
    }

    #[test]
    #[ignore = "needs a proxy on 127.0.0.1:7890"]
    fn a_request_goes_through_the_proxy() {
        let proxy = ProxyConfig {
            enabled: true,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 7890,
        };
        let (status, body) = request(
            "POST",
            TOKEN_URL,
            &[
                (
                    "Content-Type".to_owned(),
                    "application/x-www-form-urlencoded".to_owned(),
                ),
                ("User-Agent".to_owned(), USER_AGENT.to_owned()),
            ],
            Some("grant_type=refresh_token"),
            &proxy,
        )
        .expect("the proxy answers");
        assert_eq!(status, 400, "{body}");
        assert!(body.contains("error"), "{body}");
    }
}

#[test]
fn sanitizes_oauth_errors_without_leaking_raw_body() {
    let json_err = sanitize_oauth_error(
        400,
        r#"{"error":"invalid_grant","error_description":"Bad Request","secret":"should-not-leak"}"#,
    );
    assert_eq!(json_err, "HTTP 400 (invalid_grant: Bad Request)");
    assert!(!json_err.contains("should-not-leak"));

    let raw_html =
        sanitize_oauth_error(502, "<html><body>upstream secret stack trace</body></html>");
    assert_eq!(raw_html, "HTTP 502");
    assert!(!raw_html.contains("stack trace"));

    let rate_limit = sanitize_oauth_error(429, r#"{"error":{"status":"RESOURCE_EXHAUSTED"}}"#);
    assert_eq!(rate_limit, "HTTP 429 (RESOURCE_EXHAUSTED)");
}

#[test]
fn pkce_pair_and_duplicate_callback_query_rejection() {
    let pkce = generate_pkce_pair().expect("pkce");
    assert_eq!(pkce.verifier.len(), 43);
    assert_eq!(pkce.challenge.len(), 43);
    assert_ne!(pkce.verifier, pkce.challenge);
    let url = auth_url_with_pkce(
        "http://127.0.0.1:8080/oauth-callback",
        "st",
        &pkce.challenge,
    );
    assert!(url.contains(&format!("code_challenge={}", pkce.challenge)));
    assert!(url.contains("code_challenge_method=S256"));

    assert!(callback_query("GET /oauth-callback?state=bad&code=abc&state=good HTTP/1.1").is_none());
    assert!(callback_query("GET /oauth-callback?state=s&code=a&code=b HTTP/1.1").is_none());
    assert!(callback_query("GET /oauth-callback?state=s&error=a&error=b HTTP/1.1").is_none());
}

#[test]
fn parse_tokens_body_clamps_extreme_expires_in() {
    let huge = parse_tokens_body(r#"{"access_token":"ya29.ok","expires_in":9223372036854775807}"#)
        .expect("huge expires_in");
    let now = nsh_core::time::unix_ms() as i64;
    assert!(huge.expires_at >= now);
    assert!(huge.expires_at <= now + 366 * 86_400 * 1000);

    let neg = parse_tokens_body(r#"{"access_token":"ya29.ok","expires_in":-500}"#)
        .expect("negative expires_in");
    assert!(neg.expires_at >= now - 1000);
}
