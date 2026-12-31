//! CLI parsing tests for `main.rs`.

use super::*;

/// `Cli` is not `Debug` (clap does not require it), so `expect_err` is out.
fn parse_error(args: &[&str]) -> clap::Error {
    use clap::Parser;
    match Cli::try_parse_from(args.iter().copied()) {
        Ok(_) => panic!("expected a parse error for {:?}", args),
        Err(err) => err,
    }
}

#[test]
fn test_kind_delimiter_parsing() {
    use clap::Parser;
    let cli = Cli::try_parse_from([
        "nostaro",
        "watch",
        "--webhook",
        "http://example.com",
        "--kind",
        "1,9735,7",
    ])
    .unwrap();
    if let Commands::Watch { kinds, .. } = cli.command {
        assert_eq!(kinds, vec![1u16, 9735u16, 7u16]);
    } else {
        panic!("wrong command");
    }
}

#[test]
fn test_no_mention_only_turns_the_p_tag_condition_off() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["nostaro", "watch", "--json", "--no-mention-only"]).unwrap();
    if let Commands::Watch {
        mention_only,
        no_mention_only,
        ..
    } = cli.command
    {
        // `mention_only` keeps its default; what `run` is given is the shared
        // derivation, which must come out false.
        assert!(no_mention_only);
        assert!(
            !commands::watch::effective_mention_only(mention_only, no_mention_only),
            "--no-mention-only must turn the p-tag condition off"
        );
    } else {
        panic!("wrong command");
    }
}

#[test]
fn test_mention_only_defaults_on() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["nostaro", "watch", "--json"]).unwrap();
    if let Commands::Watch {
        mention_only,
        no_mention_only,
        ..
    } = cli.command
    {
        assert!(
            commands::watch::effective_mention_only(mention_only, no_mention_only),
            "the p-tag condition is on by default"
        );
    } else {
        panic!("wrong command");
    }
}

#[test]
fn test_mention_only_and_no_mention_only_conflict() {
    use clap::Parser;
    let parsed = Cli::try_parse_from([
        "nostaro",
        "watch",
        "--json",
        "--mention-only",
        "--no-mention-only",
    ]);
    let err = match parsed {
        Ok(_) => panic!("contradictory flags must be rejected"),
        Err(e) => e,
    };
    assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
}

#[test]
fn test_match_mode_defaults_to_any() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["nostaro", "watch", "--json"]).unwrap();
    if let Commands::Watch { match_mode, .. } = cli.command {
        assert_eq!(match_mode, commands::watch::MatchMode::Any);
    } else {
        panic!("wrong command");
    }
}

#[test]
fn test_match_mode_all_is_accepted() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["nostaro", "watch", "--json", "--match", "all"]).unwrap();
    if let Commands::Watch { match_mode, .. } = cli.command {
        assert_eq!(match_mode, commands::watch::MatchMode::All);
    } else {
        panic!("wrong command");
    }
}

#[test]
fn test_silence_timeout_defaults_to_15_minutes() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["nostaro", "watch", "--json"]).unwrap();
    if let Commands::Watch {
        silence_timeout, ..
    } = cli.command
    {
        assert_eq!(
            silence_timeout,
            commands::watch::DEFAULT_SILENCE_TIMEOUT_MINS
        );
    } else {
        panic!("wrong command");
    }
}

#[test]
fn test_silence_timeout_is_accepted() {
    use clap::Parser;
    let cli =
        Cli::try_parse_from(["nostaro", "watch", "--json", "--silence-timeout", "30"]).unwrap();
    if let Commands::Watch {
        silence_timeout, ..
    } = cli.command
    {
        assert_eq!(silence_timeout, 30);
    } else {
        panic!("wrong command");
    }
}

#[test]
fn test_event_file_replaces_the_inline_flags() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["nostaro", "event", "--file", "/tmp/event.json"]).unwrap();
    match cli.command {
        Commands::Event {
            kind,
            tag,
            content,
            file,
        } => {
            // --kind is not required once --file is given.
            assert_eq!(kind, None);
            assert!(tag.is_empty());
            assert_eq!(content, None);
            assert_eq!(file, Some(PathBuf::from("/tmp/event.json")));
        }
        _ => panic!("wrong command"),
    }
}

#[test]
fn test_event_inline_flags_still_parse() {
    use clap::Parser;
    let cli = Cli::try_parse_from([
        "nostaro",
        "event",
        "--kind",
        "1",
        "--tag",
        "t,nostr",
        "--content",
        "hi",
    ])
    .unwrap();
    match cli.command {
        Commands::Event {
            kind,
            tag,
            content,
            file,
        } => {
            assert_eq!(kind, Some(1));
            assert_eq!(tag, vec!["t,nostr".to_string()]);
            assert_eq!(content.as_deref(), Some("hi"));
            assert_eq!(file, None);
        }
        _ => panic!("wrong command"),
    }
}

#[test]
fn test_event_file_conflicts_with_inline_flags() {
    for extra in [["--kind", "1"], ["--tag", "t,nostr"], ["--content", "hi"]] {
        let mut args = vec!["nostaro", "event", "--file", "/tmp/event.json"];
        args.extend_from_slice(&extra);
        assert_eq!(
            parse_error(&args).kind(),
            clap::error::ErrorKind::ArgumentConflict,
            "--file must not be combined with {:?}",
            extra
        );
    }
}

#[test]
fn test_event_without_kind_or_file_is_rejected() {
    assert_eq!(
        parse_error(&["nostaro", "event"]).kind(),
        clap::error::ErrorKind::MissingRequiredArgument
    );
}

#[test]
fn test_out_is_global_and_defaults_to_stdout() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["nostaro", "following"]).unwrap();
    assert_eq!(cli.out, None);
    assert_eq!(cli.out_format, None);

    let cli = Cli::try_parse_from([
        "nostaro",
        "following",
        "--out",
        "/tmp/following.json",
        "--out-format",
        "json",
    ])
    .unwrap();
    assert_eq!(cli.out, Some(PathBuf::from("/tmp/following.json")));
    assert_eq!(cli.out_format, Some(OutFormat::Json));
}

#[test]
fn test_json_out_is_gated_to_the_commands_that_produce_it() {
    use clap::Parser;
    let supported: [&[&str]; 9] = [
        &["nostaro", "following"],
        &["nostaro", "followers"],
        &["nostaro", "timeline"],
        // The global feed is the bulkiest read of the lot, so it has to be
        // able to leave stdout. It rides on Timeline, so the pre-dispatch
        // gate already covers it — this pins that it stays covered.
        &["nostaro", "timeline", "--global"],
        &["nostaro", "search", "query"],
        &["nostaro", "get", "note1abc"],
        &["nostaro", "profile", "show"],
        &["nostaro", "petname", "list"],
        &["nostaro", "petname", "set", "--from-file", "/tmp/p.json"],
    ];
    for args in supported {
        let cli = Cli::try_parse_from(args.iter().copied()).unwrap();
        assert!(cli.command.writes_json_body(), "{:?}", args);
    }

    // Publishing commands must be refused *before* they run, otherwise the
    // event goes out and the process still exits non-zero.
    let unsupported: [&[&str]; 5] = [
        &["nostaro", "profile", "set", "--name", "x"],
        &["nostaro", "post", "hi"],
        &["nostaro", "event", "--file", "/tmp/event.json"],
        &["nostaro", "follow", "npub1abc"],
        &["nostaro", "pubkey"],
    ];
    for args in unsupported {
        let cli = Cli::try_parse_from(args.iter().copied()).unwrap();
        assert!(!cli.command.writes_json_body(), "{:?}", args);
    }
}

/// `timeline` without `--global` is the follow-based view it has always
/// been; the global feed is opt-in.
#[test]
fn test_timeline_is_follow_based_unless_global_is_asked_for() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["nostaro", "timeline"]).unwrap();
    match cli.command {
        Commands::Timeline {
            limit,
            with_reactions,
            global,
            ..
        } => {
            assert_eq!(limit, 20);
            assert!(!with_reactions);
            assert!(!global, "timeline defaults to your follow set");
        }
        _ => panic!("wrong command"),
    }
}

/// `--limit` means the same thing with and without `--global`: no separate
/// default, no cap of its own.
#[test]
fn test_timeline_global_takes_the_same_limit() {
    use clap::Parser;
    for (args, expected) in [
        (vec!["nostaro", "timeline", "--global"], 20usize),
        (vec!["nostaro", "timeline", "--global", "-l", "50"], 50),
        (
            vec!["nostaro", "timeline", "--global", "--limit", "500"],
            500,
        ),
    ] {
        let cli = Cli::try_parse_from(args.iter().copied()).unwrap();
        match cli.command {
            Commands::Timeline { limit, global, .. } => {
                assert!(global, "{:?}", args);
                assert_eq!(limit, expected, "{:?}", args);
            }
            _ => panic!("wrong command"),
        }
    }
}

#[test]
fn test_petname_set_takes_a_user_and_a_name_or_a_file() {
    use clap::Parser;
    for args in [
        &["set"][..],
        &["set", "npub1abc"],
        &["set", "npub1abc", "alice", "--from-file", "/tmp/p.json"],
    ] {
        parse_error(&[&["nostaro", "petname"], args].concat());
    }
    Cli::try_parse_from(["nostaro", "petname", "set", "npub1abc", "alice"]).unwrap();
}

#[test]
fn test_out_format_requires_out() {
    // --out-format alone would silently do nothing, so it is rejected.
    assert_eq!(
        parse_error(&["nostaro", "following", "--out-format", "json"]).kind(),
        clap::error::ErrorKind::MissingRequiredArgument
    );
}

/// Issue #18: `post`/`reply` take an opt-in `--json` flag; it defaults off so
/// the existing text output is untouched.
#[test]
fn test_post_and_reply_accept_json_flag() {
    use clap::Parser;

    let cli = Cli::try_parse_from(["nostaro", "post", "hi", "--json"]).unwrap();
    match cli.command {
        Commands::Post { json, .. } => assert!(json, "--json must set the flag"),
        _ => panic!("wrong command"),
    }

    let cli = Cli::try_parse_from(["nostaro", "reply", "note1abc", "hi", "--json"]).unwrap();
    match cli.command {
        Commands::Reply { json, .. } => assert!(json, "--json must set the flag"),
        _ => panic!("wrong command"),
    }

    // Default off: the flag is opt-in, so plain `post`/`reply` are unchanged.
    let cli = Cli::try_parse_from(["nostaro", "post", "hi"]).unwrap();
    match cli.command {
        Commands::Post { json, .. } => assert!(!json, "--json defaults off"),
        _ => panic!("wrong command"),
    }
    let cli = Cli::try_parse_from(["nostaro", "reply", "note1abc", "hi"]).unwrap();
    match cli.command {
        Commands::Reply { json, .. } => assert!(!json, "--json defaults off"),
        _ => panic!("wrong command"),
    }
}

#[test]
fn test_vanity_positional_prefix() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["nostaro", "vanity", "abc"]).unwrap();
    match cli.command {
        Commands::Vanity {
            prefix,
            prefix_flag,
            json,
            ..
        } => {
            assert_eq!(prefix.as_deref(), Some("abc"));
            assert_eq!(prefix_flag, None);
            assert!(!json);
        }
        _ => panic!("wrong command"),
    }
}

#[test]
fn test_vanity_json_prefix_flag_no_positional() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["nostaro", "vanity", "--json", "--prefix=abc"]).unwrap();
    match cli.command {
        Commands::Vanity {
            prefix,
            prefix_flag,
            json,
            ..
        } => {
            assert_eq!(prefix, None);
            assert_eq!(prefix_flag.as_deref(), Some("abc"));
            assert!(json);
        }
        _ => panic!("wrong command"),
    }
}

#[test]
fn test_vanity_no_prefix_at_all_is_valid() {
    use clap::Parser;
    // Omitting the prefix entirely must parse successfully (empty prefix means
    // "return a random key immediately"), not error out like the old required
    // positional argument did.
    let cli = Cli::try_parse_from(["nostaro", "vanity", "--json"]).unwrap();
    match cli.command {
        Commands::Vanity {
            prefix,
            prefix_flag,
            json,
            ..
        } => {
            assert_eq!(prefix, None);
            assert_eq!(prefix_flag, None);
            assert!(json);
        }
        _ => panic!("wrong command"),
    }
}

/// `timeline --author` reads one user's notes; `--until` / `--since` page any listing.
#[test]
fn test_timeline_author_and_window() {
    use clap::Parser;
    let cli = Cli::try_parse_from([
        "nostaro",
        "timeline",
        "--author",
        "npub1example",
        "--until",
        "1700000000",
        "--since",
        "1600000000",
        "--with-names",
        "--with-counts",
    ])
    .unwrap();
    match cli.command {
        Commands::Timeline {
            author,
            window,
            extras,
            global,
            follows_only,
            ..
        } => {
            assert_eq!(author.as_deref(), Some("npub1example"));
            assert_eq!(window.until, Some(1_700_000_000));
            assert_eq!(window.since, Some(1_600_000_000));
            assert!(extras.with_names && extras.with_counts);
            assert!(!global && !follows_only);
        }
        _ => panic!("wrong command"),
    }
}

/// One scope at a time: the global feed, one author, or the follows only.
#[test]
fn test_timeline_scopes_conflict() {
    for args in [
        vec!["nostaro", "timeline", "--global", "--author", "npub1x"],
        vec!["nostaro", "timeline", "--global", "--follows-only"],
        vec![
            "nostaro",
            "timeline",
            "--author",
            "npub1x",
            "--follows-only",
        ],
    ] {
        assert_eq!(
            parse_error(&args).kind(),
            clap::error::ErrorKind::ArgumentConflict,
            "{:?}",
            args
        );
    }
}

#[test]
fn test_search_takes_a_window() {
    use clap::Parser;
    let cli = Cli::try_parse_from([
        "nostaro",
        "search",
        "rust",
        "--until",
        "42",
        "--relay",
        "wss://a.example",
        "--relay",
        "wss://b.example",
    ])
    .unwrap();
    match cli.command {
        Commands::Search {
            query,
            window,
            relays,
            ..
        } => {
            assert_eq!(query, "rust");
            assert_eq!(window.until, Some(42));
            assert_eq!(relays, vec!["wss://a.example", "wss://b.example"]);
        }
        _ => panic!("wrong command"),
    }
}

/// `get` takes several ids and the reference / thread options.
#[test]
fn test_get_takes_many_ids_and_thread_options() {
    use clap::Parser;
    let cli = Cli::try_parse_from([
        "nostaro",
        "get",
        "note1a",
        "nevent1b",
        "--with-refs",
        "--ancestors",
        "5",
        "--replies",
        "20",
    ])
    .unwrap();
    match cli.command {
        Commands::Get {
            event_ids,
            with_refs,
            ancestors,
            replies,
            ..
        } => {
            assert_eq!(event_ids, vec!["note1a", "nevent1b"]);
            assert!(with_refs);
            assert_eq!((ancestors, replies), (5, 20));
        }
        _ => panic!("wrong command"),
    }
    assert_eq!(
        parse_error(&["nostaro", "get"]).kind(),
        clap::error::ErrorKind::MissingRequiredArgument
    );
}
