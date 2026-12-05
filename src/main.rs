use clap::{Parser, Subcommand};
use nostaro::commands;
use nostaro::output::{self, OutFormat};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "nostaro", version, about = "A Nostr CLI tool")]
struct Cli {
    /// Path to the config file to use (defaults to ~/.nostaro/config.toml)
    #[arg(long, global = true, env = "NOSTARO_CONFIG")]
    config: Option<PathBuf>,

    /// Write the bulk output to this file (overwriting it) instead of stdout;
    /// stdout then keeps only the summary. Supported by: following, followers,
    /// timeline, search
    #[arg(long, global = true)]
    out: Option<PathBuf>,

    /// Format of the --out file: text (default, same listing as stdout) or json
    #[arg(long, global = true, value_enum, requires = "out")]
    out_format: Option<OutFormat>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Initialize nostaro with a new or existing keypair
    Init,

    /// Print your public key (hex) to stdout
    Pubkey,

    /// Post a text note to Nostr (kind:1)
    Post {
        /// The message to post
        message: String,
        /// Quote repost: nevent1 or note1 to quote
        #[arg(long)]
        quote: Option<String>,
        /// Mention a user (hex or npub1): adds a p tag and prefixes nostr:npub1… to the note
        #[arg(long)]
        mention: Option<String>,
        /// Print the published event id as a JSON line ({"event_id":"<hex>"}) on
        /// stdout; status messages then go to stderr
        #[arg(long)]
        json: bool,
    },

    /// Reply to a note (kind:1 with e/p tags)
    Reply {
        /// Note ID to reply to (note1... or hex)
        note_id: String,
        /// Reply message
        message: String,
        /// Print the published event id as a JSON line ({"event_id":"<hex>"}) on
        /// stdout; status messages then go to stderr
        #[arg(long)]
        json: bool,
    },

    /// Repost a note (kind:6)
    Repost {
        /// Note ID to repost (note1... or hex)
        note_id: String,
    },

    /// View your timeline (--global for the relay-wide feed)
    Timeline {
        /// Maximum number of notes to fetch
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
        /// Show reactions for each note
        #[arg(long)]
        with_reactions: bool,
        /// Fetch the newest kind:1 from the relays without filtering by author,
        /// instead of the notes of the people you follow
        #[arg(long)]
        global: bool,
    },

    /// Search notes (NIP-50)
    Search {
        /// Search query
        query: String,
        /// Maximum number of results
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },

    /// View or set a Nostr profile
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },

    /// Follow a user (kind:3), or every user in a saved listing file
    Follow {
        /// Public key (npub or hex) to follow
        npub: Option<String>,
        /// Follow every pubkey in a listing file saved by `following --out`
        /// ({"count","users"} JSON, a JSON array, or one npub/hex per line).
        /// The whole set is published as one kind:3 event
        #[arg(
            long,
            value_name = "FILE",
            conflicts_with = "npub",
            required_unless_present = "npub"
        )]
        from_file: Option<PathBuf>,
        /// With --from-file: publish exactly the file's set, dropping everyone who is
        /// not in it (default: add the file's set to the current follows)
        #[arg(long, requires = "from_file")]
        replace: bool,
    },

    /// Unfollow a user (kind:3), or every user in a saved listing file
    Unfollow {
        /// Public key (npub or hex) to unfollow
        npub: Option<String>,
        /// Unfollow every pubkey in a listing file saved by `following --out`
        /// ({"count","users"} JSON, a JSON array, or one npub/hex per line).
        /// The whole set is published as one kind:3 event
        #[arg(
            long,
            value_name = "FILE",
            conflicts_with = "npub",
            required_unless_present = "npub"
        )]
        from_file: Option<PathBuf>,
        /// With --from-file: remove exactly the file's set (the default)
        #[arg(long, requires = "from_file", conflicts_with = "all")]
        only: bool,
        /// With --from-file: unfollow everyone (publishes an empty kind:3 list)
        #[arg(long, requires = "from_file", conflicts_with = "only")]
        all: bool,
    },

    /// List users you're following
    Following {
        /// Public key (npub, hex, or nprofile) to look up; defaults to your own
        npub: Option<String>,
    },

    /// List followers
    Followers {
        /// Public key (npub, hex, or nprofile) to look up; defaults to your own
        npub: Option<String>,
    },

    /// React to a note (kind:7)
    React {
        /// Note ID (note1... or hex)
        note_id: String,
        /// Reaction emoji (default: ⚡)
        #[arg(default_value = "\u{26A1}")]
        emoji: String,
    },

    /// Direct messages (NIP-44/NIP-17)
    Dm {
        #[command(subcommand)]
        action: DmAction,
    },

    /// Send a zap (NIP-57)
    Zap {
        /// Target npub or note ID
        target: String,
        /// Amount in satoshis
        amount: u64,
        /// Optional message
        #[arg(short, long)]
        message: Option<String>,
    },

    /// Channel commands (NIP-28)
    Channel {
        #[command(subcommand)]
        action: ChannelAction,
    },

    /// Upload a file via Blossom (default) or NIP-96
    Upload {
        /// Path to the file to upload
        file: String,
        /// Custom upload server URL
        #[arg(long)]
        server: Option<String>,
        /// Use NIP-96 instead of Blossom
        #[arg(long)]
        nip96: bool,
    },

    /// Manage the local cache
    Cache {
        #[command(subcommand)]
        action: CacheAction,
    },

    /// Manage relay connections
    Relay {
        #[command(subcommand)]
        action: RelayAction,
    },

    /// Watch for mentions, replies, and reactions in real-time
    Watch {
        /// Discord webhook URL (required unless --json is used)
        #[arg(long)]
        webhook: Option<String>,
        /// Target npub to watch (defaults to your own)
        #[arg(long)]
        npub: Option<String>,
        /// NIP-28 channel ID to watch (hex)
        #[arg(long)]
        channel: Option<String>,
        /// Keywords to watch (can be specified multiple times)
        #[arg(long = "keyword")]
        keywords: Vec<String>,
        /// Event kinds to watch, repeatable or comma-separated (e.g. --kind 1,9735,7)
        #[arg(long = "kind", value_delimiter = ',')]
        kinds: Vec<u16>,
        /// Only receive events that mention (p-tag) the target pubkey (default: true)
        #[arg(long, default_value_t = true)]
        mention_only: bool,
        /// Disable mention-only mode (receive all events of watched kinds)
        #[arg(long, conflicts_with = "mention_only")]
        no_mention_only: bool,
        /// Only receive events from these authors, npub or hex (can be specified multiple times)
        #[arg(long = "author")]
        authors: Vec<String>,
        /// How to combine the mention/keyword/author conditions: "any" keeps events matching
        /// at least one of them (default), "all" requires all of them
        /// (e.g. --author X --keyword foo --match all = posts by X that also contain "foo")
        #[arg(long = "match", value_enum, default_value_t = commands::watch::MatchMode::Any)]
        match_mode: commands::watch::MatchMode,
        /// Connect only to these relays, ignoring the config's relay list (can be specified multiple times)
        #[arg(long = "relay")]
        relays: Vec<String>,
        /// Output matched events as JSON Lines on stdout instead of sending to Discord
        #[arg(long)]
        json: bool,
        /// Only pass events authored by someone on your own follow list (kind:3). The
        /// follow set is read at start-up and tracked for replacements; the p-tag mention
        /// subscription is not opened in this mode (anyone can p-tag you), so a non-followee
        /// can never reach you. Combines with --author (union) and --match.
        #[arg(long)]
        only_follows: bool,
        /// Minutes of EVENT silence on one relay before disconnect/connect + re-REQ
        /// (default: 15)
        #[arg(
            long,
            default_value_t = commands::watch::DEFAULT_SILENCE_TIMEOUT_MINS,
            value_parser = clap::value_parser!(u64).range(1..)
        )]
        silence_timeout: u64,
    },

    /// Post a custom kind Nostr event
    Event {
        /// Event kind number
        #[arg(short, long, required_unless_present = "file")]
        kind: Option<u16>,
        /// Tags in "key,value" format (repeatable)
        #[arg(short, long)]
        tag: Vec<String>,
        /// Event content (defaults to empty)
        #[arg(short, long)]
        content: Option<String>,
        /// Read the whole unsigned event from a JSON file:
        /// {"kind":3,"content":"","tags":[["p","<hex>"],...]}.
        /// nostaro adds pubkey/created_at/id/sig. Cannot be combined with
        /// --kind/--tag/--content
        #[arg(short = 'f', long, conflicts_with_all = ["kind", "tag", "content"])]
        file: Option<PathBuf>,
    },

    /// Decode a Nostr bech32 entity (npub, nsec, note, nprofile, nevent, naddr)
    Decode {
        /// The bech32-encoded entity to decode
        entity: String,
    },

    /// Get an event by ID, note1, or nevent1
    Get {
        /// Event ID, note1, or nevent1 bech32 string
        event_id: String,
    },

    /// Search for a vanity npub with a given prefix (omit for an immediate random key)
    Vanity {
        /// Desired prefix after npub1 (positional form)
        prefix: Option<String>,
        /// Desired prefix after npub1 (flag form; takes precedence over the positional
        /// argument if both are given). Does not read or write any config/secret-key file.
        #[arg(long = "prefix")]
        prefix_flag: Option<String>,
        /// Number of threads (default: CPU cores)
        #[arg(short, long)]
        threads: Option<usize>,
        /// Output the result as a single JSON line on stdout; progress goes to stderr
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum ProfileAction {
    /// Show a Nostr profile
    Show {
        /// Public key (npub or hex) to look up; defaults to your own
        #[arg(short = 'p', long)]
        pubkey: Option<String>,
    },
    /// Set your profile metadata (kind:0)
    Set {
        /// Name (username)
        #[arg(long)]
        name: Option<String>,
        /// Display name
        #[arg(long)]
        display_name: Option<String>,
        /// About / bio
        #[arg(long)]
        about: Option<String>,
        /// Profile picture URL
        #[arg(long)]
        picture: Option<String>,
        /// Lightning address (lud16)
        #[arg(long)]
        lud16: Option<String>,
        /// LNURL pay URL (lud06)
        #[arg(long)]
        lud06: Option<String>,
        /// NIP-05 identifier
        #[arg(long)]
        nip05: Option<String>,
        /// Banner image URL
        #[arg(long)]
        banner: Option<String>,
        /// Website URL
        #[arg(long)]
        website: Option<String>,
    },
}

#[derive(Subcommand)]
enum DmAction {
    /// Send a direct message
    Send {
        /// Recipient npub or hex pubkey
        npub: String,
        /// Message to send
        message: String,
        /// Use NIP-04 (kind:4) instead of NIP-17
        #[arg(long)]
        nip04: bool,
    },
    /// Read received direct messages
    Read {
        /// Filter by sender npub (optional)
        npub: Option<String>,
    },
}

#[derive(Subcommand)]
enum ChannelAction {
    /// Create a new channel (kind:40)
    Create {
        /// Channel name
        #[arg(long)]
        name: String,
        /// Channel description
        #[arg(long)]
        about: Option<String>,
        /// Channel picture URL
        #[arg(long)]
        picture: Option<String>,
    },
    /// Edit channel metadata (kind:41)
    Edit {
        /// Channel ID (hex or note1...)
        id: String,
        /// New channel name
        #[arg(long)]
        name: String,
        /// New channel description
        #[arg(long)]
        about: Option<String>,
        /// New channel picture URL
        #[arg(long)]
        picture: Option<String>,
    },
    /// List channels
    List,
    /// Read channel messages
    Read {
        /// Channel ID (hex or note1...)
        id: String,
    },
    /// Post a message to a channel
    Post {
        /// Channel ID (hex or note1...)
        id: String,
        /// Message to post
        message: String,
    },
}

#[derive(Subcommand)]
enum CacheAction {
    /// Clear all cached data
    Clear,
    /// Show cache statistics
    Stats,
}

#[derive(Subcommand)]
enum RelayAction {
    /// Add a relay
    Add {
        /// Relay WebSocket URL (e.g. wss://relay.damus.io)
        url: String,
    },
    /// Remove a relay
    Remove {
        /// Relay WebSocket URL to remove
        url: String,
    },
    /// List all configured relays
    List,
}

/// The commands that can produce an `--out-format json` document.
const JSON_OUT_COMMANDS: &str = "following, followers, timeline, search";

impl Commands {
    /// Whether this command writes a JSON body.
    ///
    /// Checked *before* the command runs. Rejecting the combination afterwards
    /// would exit non-zero on a command that has already published an event,
    /// and an automation retrying on a non-zero exit would then post twice.
    fn writes_json_body(&self) -> bool {
        matches!(
            self,
            Commands::Following { .. }
                | Commands::Followers { .. }
                | Commands::Timeline { .. }
                | Commands::Search { .. }
        )
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    if cli.out_format == Some(OutFormat::Json) && !cli.command.writes_json_body() {
        use clap::CommandFactory;
        Cli::command()
            .error(
                clap::error::ErrorKind::InvalidValue,
                format!(
                    "--out-format json is only supported by: {}. \
                     This command has no JSON output; re-run without --out-format json.",
                    JSON_OUT_COMMANDS
                ),
            )
            .exit();
    }

    if let Some(path) = cli.config {
        nostaro::config::NostaroConfig::set_config_path_override(path);
    }

    output::configure(cli.out, cli.out_format.unwrap_or_default());

    match dispatch(cli.command).await {
        Ok(()) => output::finish(),
        Err(err) => {
            // The sink lives in a `static`, so nothing flushes it for us.
            output::flush();
            Err(err)
        }
    }
}

async fn dispatch(command: Commands) -> anyhow::Result<()> {
    match command {
        Commands::Init => commands::init::run().await?,
        Commands::Pubkey => commands::pubkey::run().await?,
        Commands::Post {
            message,
            quote,
            mention,
            json,
        } => commands::post::run(&message, quote.as_deref(), mention.as_deref(), json).await?,
        Commands::Reply {
            note_id,
            message,
            json,
        } => commands::reply::run(&note_id, &message, json).await?,
        Commands::Repost { note_id } => commands::repost::run(&note_id).await?,
        Commands::Timeline {
            limit,
            with_reactions,
            global,
        } => {
            // The flag is a bool on the command line; past this point it is a
            // scope, so it can no longer be confused with `with_reactions`.
            let scope = if global {
                commands::timeline::TimelineScope::Global
            } else {
                commands::timeline::TimelineScope::Following
            };
            commands::timeline::run(limit, with_reactions, scope).await?
        }
        Commands::Search { query, limit } => commands::search::run(&query, limit).await?,
        Commands::Profile { action } => match action {
            ProfileAction::Show { pubkey } => commands::profile::show(pubkey.as_deref()).await?,
            ProfileAction::Set {
                name,
                display_name,
                about,
                picture,
                lud16,
                lud06,
                nip05,
                banner,
                website,
            } => {
                commands::profile::set(
                    name.as_deref(),
                    display_name.as_deref(),
                    about.as_deref(),
                    picture.as_deref(),
                    lud16.as_deref(),
                    lud06.as_deref(),
                    nip05.as_deref(),
                    banner.as_deref(),
                    website.as_deref(),
                )
                .await?
            }
        },
        Commands::Follow {
            npub,
            from_file,
            replace,
        } => match (npub, from_file) {
            (_, Some(path)) => commands::follow::follow_from_file(&path, replace).await?,
            (Some(npub), None) => commands::follow::follow(&npub).await?,
            (None, None) => anyhow::bail!("follow needs a pubkey or --from-file"),
        },
        Commands::Unfollow {
            npub,
            from_file,
            all,
            ..
        } => match (npub, from_file) {
            (_, Some(path)) => commands::follow::unfollow_from_file(&path, all).await?,
            (Some(npub), None) => commands::follow::unfollow(&npub).await?,
            (None, None) => anyhow::bail!("unfollow needs a pubkey or --from-file"),
        },
        Commands::Following { npub } => commands::follow::following(npub.as_deref()).await?,
        Commands::Followers { npub } => commands::follow::followers(npub.as_deref()).await?,
        Commands::React { note_id, emoji } => commands::react::run(&note_id, &emoji).await?,
        Commands::Dm { action } => match action {
            DmAction::Send {
                npub,
                message,
                nip04,
            } => commands::dm::send(&npub, &message, nip04).await?,
            DmAction::Read { npub } => commands::dm::read(npub.as_deref()).await?,
        },
        Commands::Zap {
            target,
            amount,
            message,
        } => commands::zap::run(&target, amount, message.as_deref()).await?,
        Commands::Channel { action } => match action {
            ChannelAction::Create {
                name,
                about,
                picture,
            } => commands::channel::create(&name, about.as_deref(), picture.as_deref()).await?,
            ChannelAction::Edit {
                id,
                name,
                about,
                picture,
            } => commands::channel::edit(&id, &name, about.as_deref(), picture.as_deref()).await?,
            ChannelAction::List => commands::channel::list().await?,
            ChannelAction::Read { id } => commands::channel::read(&id).await?,
            ChannelAction::Post { id, message } => commands::channel::post(&id, &message).await?,
        },
        Commands::Upload {
            file,
            server,
            nip96,
        } => commands::upload::run(&file, server.as_deref(), nip96).await?,
        Commands::Cache { action } => match action {
            CacheAction::Clear => commands::cache::clear().await?,
            CacheAction::Stats => commands::cache::stats().await?,
        },
        Commands::Relay { action } => match action {
            RelayAction::Add { url } => commands::relay::add(&url).await?,
            RelayAction::Remove { url } => commands::relay::remove(&url).await?,
            RelayAction::List => commands::relay::list().await?,
        },
        Commands::Event {
            kind,
            tag,
            content,
            file,
        } => commands::event::run(kind, tag, content, file.as_deref()).await?,
        Commands::Watch {
            webhook,
            npub,
            channel,
            keywords,
            kinds,
            mention_only,
            no_mention_only,
            authors,
            match_mode,
            relays,
            json,
            only_follows,
            silence_timeout,
        } => {
            commands::watch::run(
                webhook.as_deref(),
                npub.as_deref(),
                channel.as_deref(),
                &keywords,
                &kinds,
                commands::watch::effective_mention_only(mention_only, no_mention_only),
                &authors,
                &relays,
                json,
                match_mode,
                only_follows,
                std::time::Duration::from_secs(silence_timeout.saturating_mul(60)),
            )
            .await?
        }
        Commands::Decode { entity } => commands::decode::run(&entity)?,
        Commands::Get { event_id } => commands::get::run(&event_id).await?,
        Commands::Vanity {
            prefix,
            prefix_flag,
            threads,
            json,
        } => {
            let prefix = prefix_flag.or(prefix).unwrap_or_default();
            commands::vanity::run(&prefix, threads, json)?
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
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
        let supported: [&[&str]; 5] = [
            &["nostaro", "following"],
            &["nostaro", "followers"],
            &["nostaro", "timeline"],
            // The global feed is the bulkiest read of the lot, so it has to be
            // able to leave stdout. It rides on Timeline, so the pre-dispatch
            // gate already covers it — this pins that it stays covered.
            &["nostaro", "timeline", "--global"],
            &["nostaro", "search", "query"],
        ];
        for args in supported {
            let cli = Cli::try_parse_from(args.iter().copied()).unwrap();
            assert!(cli.command.writes_json_body(), "{:?}", args);
        }

        // Publishing commands must be refused *before* they run, otherwise the
        // event goes out and the process still exits non-zero.
        let unsupported: [&[&str]; 4] = [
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
}
