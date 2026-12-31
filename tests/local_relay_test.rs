//! What nostaro does with the answers of relays, tried against relays on localhost. The follow
//! and petname commands are run as a user runs them.

#[path = "support/fake_relay.rs"]
mod fake_relay;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use fake_relay::{FakeRelay, Reads};
use nostaro::commands::watch::get_author_name;
use nostaro::config::NostaroConfig;
use nostr_sdk::prelude::*;

/// An account with its own config directory.
struct Account {
    keys: Keys,
    dir: PathBuf,
}

impl Account {
    fn new(relays: &[&FakeRelay]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "nostaro_contact_list_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let account = Self {
            keys: Keys::generate(),
            dir,
        };
        account.use_relays(relays);
        account
    }

    fn use_relays(&self, relays: &[&FakeRelay]) {
        NostaroConfig {
            secret_key: Some(self.keys.secret_key().to_secret_hex()),
            relays: relays.iter().map(|relay| relay.url.clone()).collect(),
            default_relays: Vec::new(),
            blossom_server: None,
            coinos_api_token_path: None,
        }
        .save_to(&self.dir.join("config.toml"))
        .unwrap();
    }

    fn contact_list(&self, tags: &[Vec<String>], created_at: Timestamp) -> Event {
        EventBuilder::new(Kind::ContactList, CONTENT)
            .tags(tags.iter().map(|tag| Tag::parse(tag).unwrap()))
            .custom_created_at(created_at)
            .sign_with_keys(&self.keys)
            .unwrap()
    }

    async fn run(&self, args: &[&str]) -> Output {
        tokio::process::Command::new(env!("CARGO_BIN_EXE_nostaro"))
            .env_remove("NOSTARO_SECRET_KEY")
            .arg("--config")
            .arg(self.dir.join("config.toml"))
            .args(args)
            .output()
            .await
            .unwrap()
    }

    async fn run_ok(&self, args: &[&str]) -> Output {
        let output = self.run(args).await;
        assert!(output.status.success(), "{args:?}: {output:?}");
        output
    }
}

impl Drop for Account {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const CONTENT: &str = "{\"wss://relay.example\":{\"read\":true}}";

fn p(user: &PublicKey, rest: &[&str]) -> Vec<String> {
    let mut tag = vec!["p".to_string(), user.to_hex()];
    tag.extend(rest.iter().map(|s| s.to_string()));
    tag
}

fn raw_tags(event: &Event) -> Vec<Vec<String>> {
    event.tags.iter().map(|t| t.as_slice().to_vec()).collect()
}

fn people<const N: usize>() -> [PublicKey; N] {
    std::array::from_fn(|_| Keys::generate().public_key())
}

#[tokio::test]
async fn follow_and_unfollow_keep_the_rest_of_the_list() {
    let relay = FakeRelay::start(Reads::Answer, vec![]).await;
    let account = Account::new(&[&relay]);
    let [alice, bob, carol, dave] = people();
    let tags = vec![
        p(&alice, &["not a relay url", "alice"]),
        vec!["t".to_string(), "friends".to_string()],
        p(&bob, &["wss://relay.example", "speaker"]),
        p(&carol, &["", "carol", "extra"]),
    ];
    // Dated in the future: the replacement has to be later still.
    let created_at = Timestamp::now() + 1000u64;
    let before = account.contact_list(&tags, created_at);
    relay.store(before);

    account.run_ok(&["follow", &dave.to_hex()]).await;
    account.run_ok(&["unfollow", &alice.to_hex()]).await;

    let published = relay.published();
    assert_eq!(published.len(), 2);
    let followed = [&tags[..], &[p(&dave, &[])]].concat();
    assert_eq!(raw_tags(&published[0]), followed);
    assert_eq!(raw_tags(&published[1]), followed[1..]);
    assert_eq!(published[0].created_at, created_at + 1u64);
    assert_eq!(published[1].created_at, created_at + 2u64);
    assert!(published.iter().all(|event| event.content == CONTENT));
}

/// The update starts from the newest list any relay has.
#[tokio::test]
async fn the_newest_copy_of_the_list_is_updated() {
    let stale = FakeRelay::start(Reads::Answer, vec![]).await;
    let current = FakeRelay::start(Reads::Answer, vec![]).await;
    let account = Account::new(&[&stale, &current]);
    let [alice, bob, carol] = people();
    let now = Timestamp::now();
    stale.store(account.contact_list(&[p(&alice, &[])], now - 100u64));
    current.store(account.contact_list(&[p(&alice, &[]), p(&bob, &[])], now - 50u64));

    account.run_ok(&["follow", &carol.to_hex()]).await;

    assert_eq!(
        raw_tags(&stale.published()[0]),
        [p(&alice, &[]), p(&bob, &[]), p(&carol, &[])]
    );
}

/// One relay has no list and the other cannot say: publishing could wipe the list.
#[tokio::test]
async fn nothing_is_published_when_the_list_may_exist_unread() {
    let empty = FakeRelay::start(Reads::Answer, vec![]).await;
    let refusing = FakeRelay::start(Reads::Refuse, vec![]).await;
    let account = Account::new(&[&empty, &refusing]);
    let [alice] = people();
    let file = account.dir.join("users.json");
    std::fs::write(&file, format!("[\"{}\"]", alice.to_hex())).unwrap();

    for args in [
        &["follow", &alice.to_hex()][..],
        &["unfollow", &alice.to_hex()],
        &["follow", "--from-file", file.to_str().unwrap()],
    ] {
        let output = account.run(args).await;
        assert!(!output.status.success(), "{args:?}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("could not read"), "{stderr}");
        assert!(stderr.contains(&refusing.url), "{stderr}");
    }
    assert!(empty.published().is_empty() && refusing.published().is_empty());
}

#[tokio::test]
async fn a_first_follow_works_when_every_relay_says_there_is_no_list() {
    let relay = FakeRelay::start(Reads::Answer, vec![]).await;
    let account = Account::new(&[&relay]);
    let [alice] = people();
    account.run_ok(&["follow", &alice.to_hex()]).await;
    assert_eq!(raw_tags(&relay.published()[0]), [p(&alice, &[])]);
}

#[tokio::test]
async fn a_list_that_was_found_is_updated_with_a_warning_about_the_other_relay() {
    let relay = FakeRelay::start(Reads::Answer, vec![]).await;
    let refusing = FakeRelay::start(Reads::Refuse, vec![]).await;
    let account = Account::new(&[&relay, &refusing]);
    let [alice, bob] = people();
    relay.store(account.contact_list(&[p(&alice, &[])], Timestamp::now()));

    let output = account.run_ok(&["follow", &bob.to_hex()]).await;

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(&refusing.url), "{stderr}");
    assert_eq!(
        raw_tags(&relay.published()[0]),
        [p(&alice, &[]), p(&bob, &[])]
    );
}

/// The SDK drops events with more tags than its default limits, which would look like an
/// empty list.
#[tokio::test]
async fn a_very_long_list_is_not_taken_for_no_list() {
    let relay = FakeRelay::start(Reads::Answer, vec![]).await;
    let account = Account::new(&[&relay]);
    let [alice, bob] = people();
    let mut tags = vec![vec!["t".to_string(), "x".to_string()]; 10_001];
    tags.push(p(&alice, &[]));
    relay.store(account.contact_list(&tags, Timestamp::now()));

    account.run_ok(&["follow", &bob.to_hex()]).await;

    assert_eq!(relay.published()[0].tags.len(), tags.len() + 1);
}

fn read_json(path: &Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[tokio::test]
async fn petnames_are_set_listed_and_removed() {
    let relay = FakeRelay::start(Reads::Answer, vec![]).await;
    let account = Account::new(&[&relay]);
    let [alice, bob, stranger] = people();
    let tags = [p(&alice, &[]), p(&bob, &["wss://relay.example"])];
    relay.store(account.contact_list(&tags, Timestamp::now()));
    let alice_npub = alice.to_bech32().unwrap();

    account
        .run_ok(&["petname", "set", &alice_npub, " al\nice "])
        .await;
    let named = &relay.published()[0];
    assert_eq!(
        raw_tags(named),
        [p(&alice, &["", "alice"]), tags[1].clone()]
    );
    assert_eq!(named.content, CONTENT);

    // The same name again, a stranger, and a name with nothing in it: no event.
    account
        .run_ok(&["petname", "set", &alice_npub, "alice"])
        .await;
    for args in [
        &["petname", "set", &stranger.to_hex(), "x"][..],
        &["petname", "remove", &stranger.to_hex()],
        &["petname", "set", &alice_npub, " \n"],
    ] {
        assert!(!account.run(args).await.status.success(), "{args:?}");
    }
    assert_eq!(relay.published().len(), 1);

    let out = account.dir.join("out.json");
    let json = ["--out", out.to_str().unwrap(), "--out-format", "json"];
    account
        .run_ok(&[&["petname", "list"][..], &json].concat())
        .await;
    let alice_entry =
        serde_json::json!({"npub": alice_npub, "hex": alice.to_hex(), "petname": "alice"});
    assert_eq!(
        read_json(&out),
        serde_json::json!({"count": 1, "users": [alice_entry]})
    );
    account.run_ok(&[&["following"][..], &json].concat()).await;
    assert_eq!(
        read_json(&out),
        serde_json::json!({"count": 2, "users": [
            alice_entry,
            {"npub": bob.to_bech32().unwrap(), "hex": bob.to_hex()},
        ]})
    );

    account.run_ok(&["petname", "remove", &alice_npub]).await;
    assert_eq!(raw_tags(&relay.published()[1]), tags);
}

#[tokio::test]
async fn a_petname_file_is_one_event_and_a_full_report() {
    let relay = FakeRelay::start(Reads::Answer, vec![]).await;
    let account = Account::new(&[&relay]);
    let [alice, bob, carol, stranger] = people();
    relay.store(account.contact_list(
        &[
            p(&alice, &[]),
            p(&bob, &["", "bob"]),
            p(&carol, &["", "carol"]),
        ],
        Timestamp::now(),
    ));
    let file = account.dir.join("petnames.json");
    let users = serde_json::json!({ "users": [
        {"npub": alice.to_bech32().unwrap(), "petname": "alice"},
        {"hex": bob.to_hex(), "petname": ""},
        {"hex": carol.to_hex(), "petname": "carol"},
        {"hex": stranger.to_hex(), "petname": "x"},
    ]});
    std::fs::write(&file, users.to_string()).unwrap();
    let out = account.dir.join("out.json");
    let args = [
        "petname",
        "set",
        "--from-file",
        file.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--out-format",
        "json",
    ];

    account.run_ok(&args).await;
    assert_eq!(
        read_json(&out),
        serde_json::json!({
            "published": true,
            "changed": [
                {"hex": alice.to_hex(), "npub": alice.to_bech32().unwrap(), "petname": "alice"},
                {"hex": bob.to_hex(), "npub": bob.to_bech32().unwrap(), "petname": ""},
            ],
            "unchanged": [carol.to_hex()],
            "not_following": [stranger.to_hex()],
        })
    );
    account.run_ok(&args).await;
    assert_eq!(read_json(&out)["published"], false);
    assert_eq!(relay.published().len(), 1);

    relay.set_reads(Reads::Refuse);
    assert!(!account.run(&args).await.status.success());
    assert_eq!(relay.published().len(), 1);
}

/// `--relay` points the search at relays that do not have the user's contact list.
#[tokio::test]
async fn petnames_show_up_next_to_notes_and_profiles() {
    let home = FakeRelay::start(Reads::Answer, vec![]).await;
    let search = FakeRelay::start(Reads::Answer, vec![]).await;
    let account = Account::new(&[&home]);
    let author = Keys::generate();
    let hex = author.public_key().to_hex();
    let tags = [p(&author.public_key(), &["", "alice"])];
    home.store(account.contact_list(&tags, Timestamp::now()));
    let note = EventBuilder::text_note("hello")
        .sign_with_keys(&author)
        .unwrap();
    home.store(note.clone());
    search.store(note.clone());

    let out = account.dir.join("out.json");
    let json = ["--out", out.to_str().unwrap(), "--out-format", "json"];
    let profile = serde_json::json!({"name": null, "display_name": null, "petname": "alice"});
    for args in [
        &["get", &note.id.to_hex(), "--with-names"][..],
        &["search", "hello", "--with-names"],
        &["search", "hello", "--with-names", "--relay", &search.url],
        &["timeline", "--with-names"],
    ] {
        let before = home.requests_for(Kind::ContactList);
        account.run_ok(&[args, &json].concat()).await;
        assert_eq!(read_json(&out)["profiles"][&hex], profile, "{args:?}");
        assert_eq!(home.requests_for(Kind::ContactList), before + 1, "{args:?}");
    }

    account
        .run_ok(&[&["profile", "show", "-p", &hex][..], &json].concat())
        .await;
    let document = read_json(&out);
    assert_eq!(document["petname"], "alice");
    assert!(document["metadata"].is_null());
}

/// The names on someone else's list are not the user's petnames.
#[tokio::test]
async fn following_someone_else_does_not_show_their_petnames() {
    let relay = FakeRelay::start(Reads::Answer, vec![]).await;
    let account = Account::new(&[&relay]);
    let other = Account::new(&[&relay]);
    let [alice] = people();
    relay.store(other.contact_list(&[p(&alice, &["", "alice"])], Timestamp::now()));

    let out = account.dir.join("out.json");
    account
        .run_ok(&[
            "following",
            &other.keys.public_key().to_hex(),
            "--out",
            out.to_str().unwrap(),
            "--out-format",
            "json",
        ])
        .await;
    let document = read_json(&out);
    assert_eq!(document["count"], 1);
    assert!(document["users"][0].get("petname").is_none());
}

#[tokio::test]
async fn watch_retries_an_author_name_it_could_not_read() {
    let relay = FakeRelay::start(Reads::Refuse, vec![]).await;
    let [alice, nameless] = [Keys::generate(), Keys::generate()];
    relay.store(
        EventBuilder::metadata(&Metadata::new().name("alice"))
            .sign_with_keys(&alice)
            .unwrap(),
    );
    let client = nostaro::client::create_client_with_relay_list(
        &Keys::generate(),
        std::slice::from_ref(&relay.url),
    )
    .await
    .unwrap();
    let mut cache = HashMap::new();

    let name = get_author_name(&client, &alice.public_key(), &mut cache).await;
    assert_eq!(name, None);
    relay.set_reads(Reads::Answer);
    let name = get_author_name(&client, &alice.public_key(), &mut cache).await;
    assert_eq!(name.as_deref(), Some("alice"));

    // Someone without a profile is asked about once.
    for _ in 0..2 {
        let name = get_author_name(&client, &nameless.public_key(), &mut cache).await;
        assert_eq!(name, None);
    }
    assert_eq!(relay.requests_for(Kind::Metadata), 3);
}

/// `Client::fetch_events` answers `Ok` with nothing here.
#[tokio::test]
async fn a_relay_that_never_answers_is_reported_as_a_failure() {
    let silent = FakeRelay::start(Reads::Ignore, vec![]).await;
    let empty = FakeRelay::start(Reads::Answer, vec![]).await;
    let keys = Keys::generate();
    let client = nostaro::client::create_client_with_relay_list(
        &keys,
        &[silent.url.clone(), empty.url.clone()],
    )
    .await
    .unwrap();
    let answers = nostaro::relay_answers::ask_every_relay(
        &client,
        &Filter::new()
            .kind(Kind::ContactList)
            .author(keys.public_key()),
        Duration::from_secs(1),
    )
    .await;
    assert_eq!(answers.len(), 2);
    for answer in answers {
        let is_silent = answer.relay == RelayUrl::parse(&silent.url).unwrap();
        assert_eq!(answer.failure.is_some(), is_silent, "{answer:?}");
    }
}
