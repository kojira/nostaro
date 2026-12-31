//! Petnames (NIP-02): the names the user's own kind:3 gives to the people on it.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{bail, Context, Result};
use nostr_sdk::prelude::*;
use serde::Deserialize;

use crate::client;
use crate::commands::contact_list::resolve_entry;
use crate::commands::follow;
use crate::config::NostaroConfig;
use crate::contact_list_event::{clean_petname, ContactListEvent, Follow};
use crate::keys;
use crate::outln;
use crate::output;
use crate::utils::resolve_pubkey;

/// A user and the petname to give them; empty removes the one they have.
type Wanted = (PublicKey, String);

/// What applying petnames to a contact list did, in the order they were asked for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Outcome {
    changed: Vec<Wanted>,
    unchanged: Vec<PublicKey>,
    not_following: Vec<PublicKey>,
}

#[derive(Deserialize)]
struct PetnameFile {
    users: Vec<PetnameEntry>,
}

/// `petname` is required: a `following` listing leaves it out for people without one, and
/// reading that as "remove" would not be what the file says.
#[derive(Deserialize)]
struct PetnameEntry {
    hex: Option<String>,
    npub: Option<String>,
    petname: String,
}

fn petname_to_set(raw: &str) -> Result<String> {
    let petname = clean_petname(raw);
    if petname.is_empty() {
        bail!("the petname {raw:?} has no visible characters");
    }
    Ok(petname)
}

/// The first entry of a user wins, as in the follow-list files.
fn parse_petname_file(raw: &str) -> Result<Vec<Wanted>> {
    let file: PetnameFile = serde_json::from_str(raw)
        .context("expected {\"users\":[{\"hex\" or \"npub\", \"petname\"}]}")?;
    let mut seen = HashSet::new();
    let mut wanted = Vec::with_capacity(file.users.len());
    for (index, entry) in file.users.iter().enumerate() {
        let Some(user) = entry.npub.as_ref().or(entry.hex.as_ref()) else {
            bail!("entry {index} has neither \"npub\" nor \"hex\"");
        };
        let pubkey = resolve_entry(index, user)?;
        let petname = if entry.petname.is_empty() {
            String::new()
        } else {
            petname_to_set(&entry.petname).with_context(|| format!("entry {index}"))?
        };
        if seen.insert(pubkey) {
            wanted.push((pubkey, petname));
        }
    }
    Ok(wanted)
}

fn apply(list: &mut ContactListEvent, wanted: Vec<Wanted>) -> Outcome {
    let mut outcome = Outcome::default();
    for (pubkey, petname) in wanted {
        if !list.contains(&pubkey) {
            outcome.not_following.push(pubkey);
        } else if list.set_petname(&pubkey, &petname) {
            outcome.changed.push((pubkey, petname));
        } else {
            outcome.unchanged.push(pubkey);
        }
    }
    outcome
}

fn outcome_json(outcome: &Outcome, published: bool) -> Result<serde_json::Value> {
    let hex = |pubkeys: &[PublicKey]| -> Vec<String> {
        pubkeys.iter().map(|pubkey| pubkey.to_hex()).collect()
    };
    let changed = outcome
        .changed
        .iter()
        .map(|(pubkey, petname)| {
            Ok(serde_json::json!({
                "hex": pubkey.to_hex(),
                "npub": pubkey.to_bech32()?,
                "petname": petname,
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(serde_json::json!({
        "published": published,
        "changed": changed,
        "unchanged": hex(&outcome.unchanged),
        "not_following": hex(&outcome.not_following),
    }))
}

/// One contact list read, and one publish if anything changes. `all_followed` makes a user
/// who is not on the list an error instead of an entry in the result.
async fn update(wanted: Vec<Wanted>, all_followed: bool) -> Result<()> {
    let config = NostaroConfig::load()?;
    let keys = keys::keys_from_config(&config)?;
    let nostr_client = client::create_client(&keys, &config).await?;

    let mut list = client::fetch_own_contact_list(&nostr_client, &keys.public_key()).await?;
    let outcome = apply(&mut list, wanted);
    if let (true, Some(pubkey)) = (all_followed, outcome.not_following.first()) {
        bail!(
            "not following {}: a petname is part of the follow list",
            pubkey.to_bech32()?
        );
    }

    let published = !outcome.changed.is_empty();
    if published {
        client::publish_contact_list(&nostr_client, &list).await?;
    }
    nostr_client.disconnect().await;

    if output::is_json() {
        output::write_json(&outcome_json(&outcome, published)?)?;
    }
    output::open_body()?;
    for (pubkey, petname) in &outcome.changed {
        let npub = pubkey.to_bech32()?;
        if petname.is_empty() {
            outln!("  {npub}  (petname removed)")?;
        } else {
            outln!("  {npub}  {petname}")?;
        }
    }
    println!(
        "{} petname(s) changed, {} unchanged, {} user(s) not followed; {}.",
        outcome.changed.len(),
        outcome.unchanged.len(),
        outcome.not_following.len(),
        if published {
            "published 1 kind:3 event"
        } else {
            "no kind:3 published"
        }
    );
    Ok(())
}

pub async fn set(user: &str, petname: &str) -> Result<()> {
    update(
        vec![(resolve_pubkey(user)?, petname_to_set(petname)?)],
        true,
    )
    .await
}

/// `petname set --from-file`: users who are not followed are reported, the rest is applied.
/// The file is checked before a relay is contacted.
pub async fn set_from_file(path: &Path) -> Result<()> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read the petname file {}", path.display()))?;
    let wanted = parse_petname_file(&raw)
        .with_context(|| format!("in the petname file {}", path.display()))?;
    update(wanted, false).await
}

pub async fn remove(user: &str) -> Result<()> {
    update(vec![(resolve_pubkey(user)?, String::new())], true).await
}

/// The followed users who have a petname. Unlike the listings that only show petnames next to
/// something else, this fails when the list could not be read.
pub async fn list() -> Result<()> {
    let config = NostaroConfig::load()?;
    let keys = keys::keys_from_config(&config)?;
    let nostr_client = client::create_client(&keys, &config).await?;
    let list = client::fetch_own_contact_list(&nostr_client, &keys.public_key()).await?;
    nostr_client.disconnect().await;

    let named: Vec<Follow> = list
        .follows()
        .into_iter()
        .filter(|follow| follow.petname.is_some())
        .collect();
    println!("{} user(s) with a petname:", named.len());
    if output::is_json() {
        return output::write_json(&follow::listing_json(&named)?);
    }
    output::open_body()?;
    for follow in &named {
        let petname = follow.petname.as_deref().unwrap_or_default();
        outln!("  {}  {}", follow.pubkey.to_bech32()?, petname)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pubkey() -> PublicKey {
        Keys::generate().public_key()
    }

    #[test]
    fn a_file_names_users_by_hex_or_npub_and_removes_with_an_empty_petname() {
        let (alice, bob) = (pubkey(), pubkey());
        let raw = serde_json::json!({ "users": [
            { "hex": alice.to_hex(), "petname": " alice\n" },
            { "npub": bob.to_bech32().unwrap(), "petname": "" },
            { "hex": alice.to_hex(), "petname": "again" },
        ]});
        assert_eq!(
            parse_petname_file(&raw.to_string()).unwrap(),
            [(alice, "alice".to_string()), (bob, String::new())]
        );
    }

    #[test]
    fn a_file_that_is_not_clear_is_refused() {
        let hex = pubkey().to_hex();
        for users in [
            serde_json::json!([{ "hex": hex }]),
            serde_json::json!([{ "hex": hex, "petname": null }]),
            serde_json::json!([{ "hex": hex, "petname": " \n" }]),
            serde_json::json!([{ "petname": "alice" }]),
            serde_json::json!([{ "hex": "zz", "petname": "alice" }]),
        ] {
            let raw = serde_json::json!({ "users": users }).to_string();
            assert!(parse_petname_file(&raw).is_err(), "{raw}");
        }
    }
}
