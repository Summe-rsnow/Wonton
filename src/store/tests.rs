use std::collections::BTreeMap;
use std::sync::Arc;

use bento::shell::{CloseBehavior, ThemeMode};
use bento::testing::MemoryStorage;
use nsh_core::element::Root;
use nsh_core::storage::{StorageBackend, StorageChange};
use nsh_core::{ApproxTextEngine, Core, prelude::*};

use super::crypto::{
    ENCRYPTED_PREFIX_V2, STORAGE_KEY, decode_storage, encode_legacy_v1_for_test, encode_storage,
};
use super::persistence::{
    Saved, SavedAccount, SavedProxy, load, load_without_os_autostart,
    seed_storage_entry_with_last_used_for_test,
};
use super::quota::{is_dead_token, merge_quota_models};
use super::state::{
    Account, State, Tone, account_card_view, account_count, commit_proxy_draft_if_dirty,
    filter_selected_account_ids, last_used_email, mark_last_used_account, move_account_in_list,
    notice, proxy, proxy_is_dirty, remove_accounts, remove_accounts_from_state,
    select_export_items, set_proxy, set_proxy_draft_fields, set_proxy_enabled,
};
use crate::google::{AccountTier, ModelQuota};
use crate::launch::{LaunchArgsConfig, ProxyConfig};

#[test]
fn a_saved_state_round_trips() {
    let saved = Saved {
        accounts: vec![SavedAccount {
            email: "a@b.c".to_owned(),
            refresh_token: "1//0gTOKEN".to_owned(),
            tier: Some(AccountTier::Ultra),
            models: vec![ModelQuota {
                name: "Claude Sonnet".to_owned(),
                remaining: 0.5,
                reset: None,
                weekly_remaining: Some(0.8),
                weekly_reset: Some("2026-11-20T00:00:00Z".to_owned()),
                is_weekly_only: false,
            }],
            fetched_at: Some(1_794_659_696_000),
        }],
        proxy: SavedProxy {
            enabled: false,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 7890,
        },
        launch_args: LaunchArgsConfig::default(),
        theme: ThemeMode::Dark,
        close_behavior: CloseBehavior::Tray,
        last_used_email: Some("a@b.c".to_owned()),
    };
    let json = serde_json::to_string(&saved).expect("json");
    assert!(json.contains("\"last_used_email\":\"a@b.c\""));
    assert_eq!(serde_json::from_str::<Saved>(&json).expect("saved"), saved);

    let without_last_used = Saved {
        last_used_email: None,
        ..saved
    };
    let omitted_json = serde_json::to_string(&without_last_used).expect("json");
    assert!(!omitted_json.contains("last_used_email"));
    assert_eq!(
        serde_json::from_str::<Saved>(&omitted_json).expect("saved"),
        without_last_used
    );
}

#[test]
fn reads_an_older_state_without_the_newer_fields_and_ignores_legacy_enterprise() {
    let saved: Saved = serde_json::from_str(
        r#"{"accounts":[{"email":"a@b.c","refresh_token":"1//0gT"},{"email":"old@b.c","refresh_token":"1//0gE","kind":"Enterprise","tier":"Enterprise","models":[{"name":"Claude 5.5&4.6 / GPT","remaining":0.8,"weekly_remaining":0.9}]}]}"#,
    )
    .expect("saved");
    assert_eq!(saved.accounts.len(), 2);
    assert_eq!(saved.accounts[0].tier, None);
    assert_eq!(saved.accounts[1].tier, None);
    assert!(saved.accounts[0].models.is_empty());
    let migrated = crate::google::summarize_quotas(&saved.accounts[1].models);
    assert_eq!(migrated.len(), 1);
    assert_eq!(migrated[0].name, "Claude 5.5 / GPT");
    assert_eq!(saved.proxy.host, "127.0.0.1");
    assert!(saved.proxy.enabled);
    assert_eq!(saved.launch_args, LaunchArgsConfig::default());
    assert_eq!(saved.theme, ThemeMode::System);
    assert_eq!(saved.close_behavior, CloseBehavior::Ask);
    assert_eq!(saved.last_used_email, None);
}

#[test]
fn knows_a_dead_refresh_token() {
    assert!(is_dead_token(
        r#"续期失败：HTTP 400 {"error":"invalid_grant"}"#
    ));
    assert!(is_dead_token("HTTP 401"));
    assert!(!is_dead_token("HTTP 500"));
}

#[test]
fn selection_and_export_items_respect_selected_or_all() {
    let state = State {
        accounts: vec![
            Account {
                id: 1,
                email: "a@b.c".to_owned(),
                refresh_token: "1//a".to_owned(),
                tier: Some(AccountTier::Pro),
                models: Vec::new(),
                fetched_at: None,
                error: None,
                needs_login: false,
                access_token: None,
                expires_at: 0,
            },
            Account {
                id: 2,
                email: "d@e.f".to_owned(),
                refresh_token: "1//d".to_owned(),
                tier: Some(AccountTier::Ultra),
                models: Vec::new(),
                fetched_at: None,
                error: None,
                needs_login: false,
                access_token: None,
                expires_at: 0,
            },
        ],
        next_id: 3,
        selected_ids: vec![2],
        ..State::default()
    };
    assert_eq!(select_export_items(&state, Some(1)).len(), 1);
    assert_eq!(select_export_items(&state, Some(1))[0].email, "a@b.c");
    let selected = select_export_items(&state, None);
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].email, "d@e.f");
    let unselected = State {
        selected_ids: Vec::new(),
        ..state
    };
    assert_eq!(select_export_items(&unselected, None).len(), 2);
}

#[test]
fn reorders_accounts_and_clamps_bounds() {
    let make = |id: u32, email: &str| Account {
        id,
        email: email.to_owned(),
        refresh_token: format!("1//{id}"),
        tier: None,
        models: Vec::new(),
        fetched_at: None,
        error: None,
        needs_login: false,
        access_token: None,
        expires_at: 0,
    };
    let mut accounts = vec![make(1, "a"), make(2, "b"), make(3, "c")];
    assert!(move_account_in_list(&mut accounts, 3, 0));
    assert_eq!(
        accounts.iter().map(|a| a.id).collect::<Vec<_>>(),
        vec![3, 1, 2]
    );
    assert!(move_account_in_list(&mut accounts, 3, 99));
    assert_eq!(
        accounts.iter().map(|a| a.id).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert!(!move_account_in_list(&mut accounts, 2, 1));
}

#[test]
fn storage_roundtrip_uses_v2_aead_and_rejects_plaintext() {
    let json = r#"{"accounts":[{"email":"secret@example.com","refresh_token":"1//secret"}]}"#;
    let encoded = encode_storage(json).expect("encoded");
    assert!(encoded.starts_with(ENCRYPTED_PREFIX_V2));
    assert!(!encoded.contains("secret@example.com"));
    assert!(!encoded.contains("1//secret"));
    assert_eq!(decode_storage(&encoded), Some(json.to_owned()));
    assert_eq!(decode_storage(json), None);
}

#[test]
fn legacy_v1_storage_migrates_to_v2_dpapi_on_load() {
    let saved = Saved {
        accounts: vec![SavedAccount {
            email: "legacy@example.com".to_owned(),
            refresh_token: "1//legacy_token".to_owned(),
            tier: Some(AccountTier::Pro),
            models: Vec::new(),
            fetched_at: None,
        }],
        ..Saved::default()
    };
    let json = serde_json::to_string(&saved).expect("json");
    let legacy_encoded = encode_legacy_v1_for_test(&json).expect("v1 encoded");
    let backend = MemoryStorage::seeded([(STORAGE_KEY, legacy_encoded)]);

    #[component]
    fn MigrateDriver() -> impl IntoElement {
        load_without_os_autostart();
        assert_eq!(account_count(), 1);
        assert_eq!(
            account_card_view(1).expect("account 1").email,
            "legacy@example.com"
        );
        view()
    }

    let mut core = Core::new(ApproxTextEngine, size(px(640.0), px(480.0)));
    core.set_storage(Some(backend.clone()));
    core.mount_root(&Root::of::<MigrateDriver>());
    let _ = core.commit();

    let migrated = backend.get(STORAGE_KEY).expect("migrated entry");
    assert!(
        migrated.starts_with(ENCRYPTED_PREFIX_V2),
        "expected v1 payload to migrate to v2, got {migrated}"
    );
    let decoded = decode_storage(&migrated).expect("decode migrated");
    let reparsed: Saved = serde_json::from_str(&decoded).expect("reparsed");
    assert_eq!(reparsed.accounts[0].email, "legacy@example.com");
    assert_eq!(reparsed.accounts[0].refresh_token, "1//legacy_token");
}

#[test]
fn save_failure_surfaces_error_notice() {
    struct FailingBackend;
    impl StorageBackend for FailingBackend {
        fn load(&self) -> Result<BTreeMap<String, String>, String> {
            Ok(BTreeMap::new())
        }
        fn write(&self, _change: StorageChange) -> Result<(), String> {
            Err("disk full".to_owned())
        }
    }

    #[component]
    fn FailDriver() -> impl IntoElement {
        load_without_os_autostart();
        let saved_ok = set_proxy(ProxyConfig::default());
        assert!(!saved_ok);
        let msg = notice().expect("error notice");
        assert_eq!(msg.tone, Tone::Bad);
        assert!(msg.text.contains("保存本地状态失败"));
        view()
    }

    let mut core = Core::new(ApproxTextEngine, size(px(640.0), px(480.0)));
    core.set_storage(Some(Arc::new(FailingBackend)));
    core.mount_root(&Root::of::<FailDriver>());
    let _ = core.commit();
}

#[test]
fn selected_account_ids_and_batch_remove_preserve_order_and_clean_selection() {
    let make = |id: u32, email: &str| Account {
        id,
        email: email.to_owned(),
        refresh_token: format!("1//{id}"),
        tier: None,
        models: Vec::new(),
        fetched_at: None,
        error: None,
        needs_login: false,
        access_token: None,
        expires_at: 0,
    };
    let mut state = State {
        accounts: vec![make(1, "a@b.c"), make(2, "d@e.f"), make(3, "g@h.i")],
        next_id: 4,
        selected_ids: vec![3, 999, 1],
        refreshing_ids: vec![1, 2],
        ..State::default()
    };
    assert_eq!(filter_selected_account_ids(&state), vec![1, 3]);
    assert_eq!(remove_accounts_from_state(&mut state, &[1, 3]), 2);
    assert_eq!(
        state.accounts.iter().map(|a| a.id).collect::<Vec<_>>(),
        vec![2]
    );
    assert!(state.selected_ids.is_empty());
    assert_eq!(state.refreshing_ids, vec![2]);
}

#[test]
fn deleting_last_used_account_clears_marker_case_insensitively() {
    let make = |id: u32, email: &str| Account {
        id,
        email: email.to_owned(),
        refresh_token: format!("1//{id}"),
        tier: None,
        models: Vec::new(),
        fetched_at: None,
        error: None,
        needs_login: false,
        access_token: None,
        expires_at: 0,
    };
    let mut state = State {
        accounts: vec![make(1, "a@b.c"), make(2, "User@Example.com")],
        next_id: 3,
        last_used_email: Some("user@example.com".to_owned()),
        ..State::default()
    };

    assert_eq!(remove_accounts_from_state(&mut state, &[1]), 1);
    assert_eq!(state.last_used_email.as_deref(), Some("user@example.com"));

    assert_eq!(remove_accounts_from_state(&mut state, &[2]), 1);
    assert_eq!(state.last_used_email, None);
}

#[test]
fn mark_last_used_account_moves_marker_persists_and_clears_on_delete() {
    let initial = seed_storage_entry_with_last_used_for_test(
        vec![
            ("a@b.c", AccountTier::Ultra, Vec::new(), None),
            ("d@e.f", AccountTier::Pro, Vec::new(), None),
        ],
        ThemeMode::Light,
        Some("a@b.c"),
    );
    let backend = MemoryStorage::seeded([initial]);

    #[component]
    fn StoreDriver() -> impl IntoElement {
        load();
        assert_eq!(last_used_email().as_deref(), Some("a@b.c"));
        assert!(account_card_view(1).unwrap().is_last_used);
        assert!(!account_card_view(2).unwrap().is_last_used);

        mark_last_used_account("   ");
        assert_eq!(last_used_email().as_deref(), Some("a@b.c"));

        mark_last_used_account("  D@E.F  ");
        assert_eq!(last_used_email().as_deref(), Some("D@E.F"));
        assert!(!account_card_view(1).unwrap().is_last_used);
        assert!(account_card_view(2).unwrap().is_last_used);
        view()
    }

    let mut core = Core::new(ApproxTextEngine, size(px(640.0), px(480.0)));
    core.set_storage(Some(backend.clone()));
    core.mount_root(&Root::of::<StoreDriver>());
    let _ = core.commit();

    #[component]
    fn ReloadDriver() -> impl IntoElement {
        load();
        assert_eq!(last_used_email().as_deref(), Some("D@E.F"));
        assert!(account_card_view(2).unwrap().is_last_used);

        remove_accounts(&[2]);
        assert_eq!(last_used_email(), None);
        assert!(!account_card_view(1).unwrap().is_last_used);
        view()
    }

    let mut core2 = Core::new(ApproxTextEngine, size(px(640.0), px(480.0)));
    core2.set_storage(Some(backend.clone()));
    core2.mount_root(&Root::of::<ReloadDriver>());
    let _ = core2.commit();

    let persisted = backend
        .get(STORAGE_KEY)
        .and_then(|raw| decode_storage(&raw))
        .and_then(|json| serde_json::from_str::<Saved>(&json).ok())
        .expect("persisted saved state");
    assert_eq!(persisted.last_used_email, None);
}

#[test]
fn merge_quota_models_preserves_unexpired_resets_and_drops_expired_on_refresh() {
    let now_ms = crate::format::parse_rfc3339("2026-11-25T10:00:00Z").expect("now");
    let prev = vec![
        ModelQuota {
            name: "Gemini".to_owned(),
            remaining: 0.84,
            reset: Some("2026-11-25T09:30:00Z".to_owned()),
            weekly_remaining: Some(0.88),
            weekly_reset: Some("2026-12-02T00:00:00Z".to_owned()),
            is_weekly_only: false,
        },
        ModelQuota {
            name: "Claude 4.6 / GPT".to_owned(),
            remaining: 0.90,
            reset: Some("2026-11-25T13:00:00Z".to_owned()),
            weekly_remaining: Some(0.95),
            weekly_reset: Some("2026-12-01T18:00:00Z".to_owned()),
            is_weekly_only: false,
        },
    ];

    let next = vec![
        ModelQuota {
            name: "Gemini".to_owned(),
            remaining: 1.0,
            reset: None,
            weekly_remaining: Some(1.0),
            weekly_reset: None,
            is_weekly_only: false,
        },
        ModelQuota {
            name: "Claude 5.5 / GPT".to_owned(),
            remaining: 1.0,
            reset: None,
            weekly_remaining: Some(1.0),
            weekly_reset: None,
            is_weekly_only: false,
        },
    ];

    let merged = merge_quota_models(&prev, next, now_ms);
    assert_eq!(merged[0].name, "Gemini");
    assert_eq!(merged[0].reset, None);
    assert_eq!(
        merged[0].weekly_reset.as_deref(),
        Some("2026-12-02T00:00:00Z")
    );

    assert_eq!(merged[1].name, "Claude 5.5 / GPT");
    assert_eq!(merged[1].reset.as_deref(), Some("2026-11-25T13:00:00Z"));
    assert_eq!(
        merged[1].weekly_reset.as_deref(),
        Some("2026-12-01T18:00:00Z")
    );

    let fresh = vec![ModelQuota {
        name: "Claude 5.5 / GPT".to_owned(),
        remaining: 0.80,
        reset: Some("2026-11-25T15:00:00Z".to_owned()),
        weekly_remaining: Some(0.90),
        weekly_reset: Some("2026-12-03T00:00:00Z".to_owned()),
        is_weekly_only: false,
    }];
    let merged_fresh = merge_quota_models(&prev, fresh, now_ms);
    assert_eq!(
        merged_fresh[0].reset.as_deref(),
        Some("2026-11-25T15:00:00Z")
    );
    assert_eq!(
        merged_fresh[0].weekly_reset.as_deref(),
        Some("2026-12-03T00:00:00Z")
    );
}

#[test]
fn wonton_keymap_registry_defaults_reject_f11_detect_conflicts_and_roundtrip_json() {
    use bento::keymap::{KeymapRebindError, PersistedKeymap, ShortcutValidationError, actions};
    use nsh_core::platform::Os;

    let mut reg = super::keymap::build_wonton_keymap_registry();
    let os = Os::Windows;

    assert_eq!(reg.effective_shortcut(actions::APP_SETTINGS), Some("mod+,"));
    assert_eq!(reg.effective_shortcut(actions::SEARCH_FOCUS), Some("mod+f"));
    assert_eq!(reg.effective_shortcut(actions::APP_REFRESH), Some("mod+r"));
    assert_eq!(
        reg.effective_shortcut(actions::NAVIGATION_BACK),
        Some("alt+left")
    );
    assert_eq!(
        reg.effective_shortcut(actions::WINDOW_FULLSCREEN),
        Some("alt+enter")
    );

    assert!(matches!(
        reg.rebind(actions::WINDOW_FULLSCREEN, "F11", os),
        Err(KeymapRebindError::Validation(
            ShortcutValidationError::Reserved { .. }
        ))
    ));

    assert!(matches!(
        reg.rebind(actions::SEARCH_FOCUS, "ctrl+,", os),
        Err(KeymapRebindError::Conflict {
            ref existing_action_id,
            ..
        }) if existing_action_id == actions::APP_SETTINGS
    ));

    let displaced = reg
        .rebind_replacing_conflicts(actions::SEARCH_FOCUS, "ctrl+,", os)
        .expect("replace conflict");
    assert_eq!(displaced, vec![actions::APP_SETTINGS.to_owned()]);
    assert_eq!(reg.effective_shortcut(actions::APP_SETTINGS), None);
    assert_eq!(
        reg.effective_shortcut(actions::SEARCH_FOCUS),
        Some("ctrl+,")
    );

    let json = reg
        .to_persisted()
        .to_json_string()
        .expect("serialize keymap");
    let mut restored = super::keymap::build_wonton_keymap_registry();
    let parsed = PersistedKeymap::from_json_str(&json).expect("parse keymap");
    restored.apply_persisted(&parsed, os);
    assert_eq!(restored.effective_shortcut(actions::APP_SETTINGS), None);
    assert_eq!(
        restored.effective_shortcut(actions::SEARCH_FOCUS),
        Some("ctrl+,")
    );

    restored.reset_action(actions::APP_SETTINGS).unwrap();
    assert_eq!(
        restored.effective_shortcut(actions::APP_SETTINGS),
        Some("mod+,")
    );
    restored.reset_all();
    assert_eq!(
        restored.effective_shortcut(actions::SEARCH_FOCUS),
        Some("mod+f")
    );
}

#[test]
fn proxy_draft_tracks_dirty_commits_valid_and_preserves_saved_on_invalid() {
    #[component]
    fn ProxyDraftDriver() -> impl IntoElement {
        assert!(set_proxy(ProxyConfig {
            enabled: true,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 7890,
        }));
        assert!(!proxy_is_dirty());

        // Matching saved values keep draft clean.
        set_proxy_draft_fields(" 127.0.0.1 ", " 7890 ");
        assert!(!proxy_is_dirty());

        // Invalid draft fails loudly without clobbering saved proxy.
        set_proxy_draft_fields("127.0.0.1", "abc");
        assert!(proxy_is_dirty());
        assert!(commit_proxy_draft_if_dirty().is_err());
        assert_eq!(proxy().port, 7890);

        // In direct mode, invalid draft does not block or overwrite saved endpoint.
        set_proxy_enabled(false);
        let direct_cfg = commit_proxy_draft_if_dirty().expect("direct mode skips draft");
        assert!(!direct_cfg.enabled);
        assert_eq!(proxy().port, 7890);

        // Re-enabling with a valid draft commits and clears dirty state.
        set_proxy_enabled(true);
        set_proxy_draft_fields("127.0.0.1", "17890");
        assert!(proxy_is_dirty());
        let committed = commit_proxy_draft_if_dirty().expect("commit valid draft");
        assert_eq!(committed.port, 17890);
        assert_eq!(proxy().port, 17890);
        assert!(!proxy_is_dirty());
        view()
    }

    let mut core = Core::new(ApproxTextEngine, size(px(640.0), px(480.0)));
    core.set_storage(Some(MemoryStorage::new()));
    core.mount_root(&Root::of::<ProxyDraftDriver>());
    let _ = core.commit();
}

#[test]
fn oauth_callback_rejects_mismatched_state_with_400_and_keeps_waiting() {
    use super::actions::{OAuthCallbackAction, evaluate_oauth_callback_line};

    assert_eq!(
        evaluate_oauth_callback_line(
            "GET /oauth-callback?code=evil&state=wrong HTTP/1.1",
            "expected-state"
        ),
        OAuthCallbackAction::Continue {
            status: "400 Bad Request",
            msg: "state 不匹配，已拒绝。",
        }
    );
    assert_eq!(
        evaluate_oauth_callback_line(
            "GET /oauth-callback?code=missing-state HTTP/1.1",
            "expected-state"
        ),
        OAuthCallbackAction::Continue {
            status: "400 Bad Request",
            msg: "state 不匹配，已拒绝。",
        }
    );
    assert_eq!(
        evaluate_oauth_callback_line("GET /favicon.ico HTTP/1.1", "expected-state"),
        OAuthCallbackAction::Continue {
            status: "200 OK",
            msg: "已忽略这次请求。",
        }
    );
    assert_eq!(
        evaluate_oauth_callback_line(
            "GET /oauth-callback?code=real-code&state=expected-state HTTP/1.1",
            "expected-state"
        ),
        OAuthCallbackAction::Code("real-code".to_owned())
    );
}

#[test]
fn oauth_request_line_reader_handles_fragmented_and_oversized_reads() {
    use super::actions::read_http_request_line;
    use std::io::{self, Read};

    struct ChunkedReader<'a> {
        data: &'a [u8],
        pos: usize,
        chunk: usize,
    }
    impl Read for ChunkedReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.pos >= self.data.len() {
                return Ok(0);
            }
            let n = self.chunk.min(buf.len()).min(self.data.len() - self.pos);
            buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    let raw = b"GET /oauth-callback?code=4%2Fabc&state=s1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
    let mut reader = ChunkedReader {
        data: raw,
        pos: 0,
        chunk: 3,
    };
    assert_eq!(
        read_http_request_line(&mut reader).as_deref(),
        Some("GET /oauth-callback?code=4%2Fabc&state=s1 HTTP/1.1")
    );

    let oversized = vec![b'A'; 9000];
    let mut big_reader = ChunkedReader {
        data: &oversized,
        pos: 0,
        chunk: 512,
    };
    assert_eq!(read_http_request_line(&mut big_reader), None);
}

#[test]
fn oauth_bounded_reader_enforces_total_request_deadline_and_cancel() {
    use super::actions::{OAuthReadStatus, read_http_request_line_bounded};
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    // Trickling client sending 1 byte every 30ms must still time out at the overall request deadline.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let trickler = std::thread::spawn(move || {
        let mut client = TcpStream::connect(addr).unwrap();
        for _ in 0..20 {
            if client.write_all(b"A").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    });
    let (mut server, _) = listener.accept().unwrap();
    let cancel = AtomicBool::new(false);
    let now = Instant::now();
    let res = read_http_request_line_bounded(
        &mut server,
        now + Duration::from_millis(120),
        now + Duration::from_secs(10),
        &cancel,
    );
    assert_eq!(res, OAuthReadStatus::InvalidOrTimedOut);
    assert!(
        now.elapsed() < Duration::from_secs(2),
        "trickling client must not extend total request deadline"
    );
    drop(server);
    let _ = trickler.join();

    // Cancel flag interrupts a stalled client promptly.
    let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let cancel2 = Arc::new(AtomicBool::new(false));
    let cancel2_bg = Arc::clone(&cancel2);
    let staller = std::thread::spawn(move || {
        let _client = TcpStream::connect(addr2).unwrap();
        std::thread::sleep(Duration::from_millis(80));
        cancel2_bg.store(true, Ordering::Release);
        std::thread::sleep(Duration::from_millis(400));
    });
    let (mut server2, _) = listener2.accept().unwrap();
    let now2 = Instant::now();
    let res2 = read_http_request_line_bounded(
        &mut server2,
        now2 + Duration::from_secs(5),
        now2 + Duration::from_secs(10),
        &cancel2,
    );
    assert_eq!(res2, OAuthReadStatus::Cancelled);
    drop(server2);
    let _ = staller.join();
}

#[test]
fn corrupt_storage_backs_up_locks_save_and_surfaces_notice() {
    use super::persistence::STORAGE_KEY_CORRUPT_BACKUP;

    let raw_corrupt = "corrupt-not-valid-envelope";
    let backend = MemoryStorage::seeded([(STORAGE_KEY, raw_corrupt.to_owned())]);

    #[component]
    fn CorruptDriver() -> impl IntoElement {
        load_without_os_autostart();
        assert_eq!(account_count(), 0);
        assert!(notice().is_some_and(|n| n.tone == Tone::Bad));
        assert!(!set_proxy(ProxyConfig::default()));
        view()
    }

    let mut core = Core::new(ApproxTextEngine, size(px(640.0), px(480.0)));
    core.set_storage(Some(backend.clone()));
    core.mount_root(&Root::of::<CorruptDriver>());
    let _ = core.commit();

    assert_eq!(backend.get(STORAGE_KEY).as_deref(), Some(raw_corrupt));
    assert_eq!(
        backend.get(STORAGE_KEY_CORRUPT_BACKUP).as_deref(),
        Some(raw_corrupt)
    );
}

#[test]
fn remove_accounts_skips_in_flight_switching_account() {
    let mut state = State {
        accounts: vec![
            Account {
                id: 1,
                email: "a@b.c".to_owned(),
                refresh_token: "1//a".to_owned(),
                tier: None,
                models: Vec::new(),
                fetched_at: None,
                error: None,
                needs_login: false,
                access_token: None,
                expires_at: 0,
            },
            Account {
                id: 2,
                email: "d@e.f".to_owned(),
                refresh_token: "1//d".to_owned(),
                tier: None,
                models: Vec::new(),
                fetched_at: None,
                error: None,
                needs_login: false,
                access_token: None,
                expires_at: 0,
            },
        ],
        switching_account_id: Some(1),
        last_used_email: Some("a@b.c".to_owned()),
        ..State::default()
    };

    assert_eq!(remove_accounts_from_state(&mut state, &[1, 2]), 1);
    assert_eq!(state.accounts.len(), 1);
    assert_eq!(state.accounts[0].id, 1);
    assert_eq!(state.last_used_email.as_deref(), Some("a@b.c"));
}

#[test]
fn merge_quota_models_drops_expired_weekly_and_non_argon_carryover() {
    let now_ms = crate::format::parse_rfc3339("2026-11-25T10:00:00Z").expect("now");
    let prev = vec![ModelQuota {
        name: "Gemini".to_owned(),
        remaining: 0.25,
        reset: Some("2026-11-25T09:00:00Z".to_owned()),
        weekly_remaining: Some(0.10),
        weekly_reset: Some("2026-11-25T09:30:00Z".to_owned()),
        is_weekly_only: false,
    }];

    // Missing weekly_remaining must NOT inherit an already-expired weekly window.
    let next_5h = vec![ModelQuota {
        name: "Gemini".to_owned(),
        remaining: 0.90,
        reset: Some("2026-11-25T14:00:00Z".to_owned()),
        weekly_remaining: None,
        weekly_reset: None,
        is_weekly_only: false,
    }];
    let merged_5h = merge_quota_models(&prev, next_5h, now_ms);
    assert_eq!(merged_5h[0].weekly_remaining, None);
    assert_eq!(merged_5h[0].weekly_reset, None);

    // Tier downgrade to weekly-only must NOT overwrite with an expired 5H window.
    let next_weekly = vec![ModelQuota {
        name: "Gemini".to_owned(),
        remaining: 0.75,
        reset: Some("2026-12-01T10:00:00Z".to_owned()),
        weekly_remaining: Some(0.75),
        weekly_reset: Some("2026-12-01T10:00:00Z".to_owned()),
        is_weekly_only: true,
    }];
    let merged_weekly = merge_quota_models(&prev, next_weekly, now_ms);
    assert!(merged_weekly[0].is_weekly_only);
    assert!((merged_weekly[0].remaining - 0.75).abs() < f32::EPSILON);
}

#[test]
fn is_dead_token_ignores_generic_400_and_proxy_401() {
    assert!(is_dead_token(
        "续期失败：HTTP 400 (invalid_grant: Bad Request)"
    ));
    assert!(is_dead_token("续期失败：HTTP 400 (unauthorized_client)"));
    assert!(is_dead_token("续期失败：HTTP 401"));
    assert!(!is_dead_token(
        "续期失败：HTTP 400 (temporarily_unavailable)"
    ));
    assert!(!is_dead_token(
        "经代理 http://127.0.0.1:7890 请求失败：HTTP 401"
    ));
}
