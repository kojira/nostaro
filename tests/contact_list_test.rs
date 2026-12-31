//! The follow and petname commands, run as a user runs them, against relays on localhost.

#[path = "support/fake_relay.rs"]
mod fake_relay;

use std::path::PathBuf;
use std::process::Output;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use fake_relay::{FakeRelay, Reads};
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
