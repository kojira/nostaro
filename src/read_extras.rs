//! Extras a reader can ask for on top of a listing of notes: the authors' names and the
//! reply / repost / reaction counts of each note.
//!
//! Both are opt-in (`--with-names`, `--with-counts`) and each is **one** relay read no matter
//! how many notes are listed: one kind:0 filter with every author, one kind:1/6/7 filter with
//! every note id. They go into the `--out-format json` document as top-level `profiles` and
//! `counts` objects keyed by hex, so the per-note shape of the existing documents is unchanged.

use anyhow::Result;
use nostr_sdk::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use crate::cache::CacheDb;

/// How many reply/repost/reaction events one counts read may return in total.
const COUNTS_READ_LIMIT: usize = 2000;

/// Which extras to add to a JSON document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Extras {
    pub names: bool,
    pub counts: bool,
}

/// One filter for *all* the profiles: kind:0 with every pubkey in a single `authors` list.
///
/// Pure — it takes pubkeys and builds a filter, it talks to no relay.
pub fn profile_batch_filter(pubkeys: Vec<PublicKey>) -> Filter {
    Filter::new()
        .kind(Kind::Metadata)
        .authors(pubkeys)
        .limit(500)
}

/// One filter for the counts of every note: kind:1 (replies), 6 (reposts) and 7 (reactions)
/// that tag any of them.
pub fn counts_filter(ids: &[EventId]) -> Filter {
    Filter::new()
        .kinds([Kind::TextNote, Kind::Repost, Kind::Reaction])
        .events(ids.iter().copied())
        .limit(COUNTS_READ_LIMIT)
}

/// The note a reply answers (NIP-10): the `e` tag marked `reply`, else the one marked `root`
/// when there is no `reply` marker, else (deprecated positional scheme) the last `e` tag.
/// `mention` tags never count.
pub fn reply_parent(event: &Event) -> Option<String> {
    let e_tags: Vec<&[String]> = event
        .tags
        .iter()
        .map(|tag| tag.as_slice())
        .filter(|tag| tag.len() >= 2 && tag[0] == "e")
        .collect();
    let marker = |tag: &&[String], m: &str| tag.get(3).map(String::as_str) == Some(m);
    let marked = e_tags
        .iter()
        .any(|tag| tag.get(3).is_some_and(|m| !m.is_empty()));
    let chosen = if marked {
        e_tags
            .iter()
            .find(|tag| marker(tag, "reply"))
            .or_else(|| e_tags.iter().find(|tag| marker(tag, "root")))
    } else {
        e_tags.last()
    }?;
    Some(chosen[1].to_lowercase())
}

/// The note a repost (kind:6) or reaction (kind:7) is about: its last `e` tag (NIP-18/25).
fn target_of(event: &Event) -> Option<String> {
    event
        .tags
        .iter()
        .map(|tag| tag.as_slice())
        .filter(|tag| tag.len() >= 2 && tag[0] == "e")
        .last()
        .map(|tag| tag[1].to_lowercase())
}

/// Count replies / reposts / reactions per note id (hex). Every listed id gets an entry, so
/// "nothing found" reads as zeros rather than as a missing key.
///
/// Pure — it counts already-fetched events.
pub fn count_by_note(ids: &[EventId], related: &[Event]) -> BTreeMap<String, serde_json::Value> {
    let mut counts: BTreeMap<String, [u64; 3]> =
        ids.iter().map(|id| (id.to_hex(), [0; 3])).collect();
    let mut seen = HashSet::new();
    for event in related {
        if !seen.insert(event.id) {
            continue;
        }
        let (slot, target) = match event.kind {
            Kind::TextNote => (0, reply_parent(event)),
            Kind::Repost => (1, target_of(event)),
            Kind::Reaction => (2, target_of(event)),
            _ => continue,
        };
        if let Some(entry) = target.and_then(|t| counts.get_mut(&t)) {
            entry[slot] += 1;
        }
    }
    counts
        .into_iter()
        .map(|(id, [replies, reposts, reactions])| {
            (
                id,
                serde_json::json!({"replies": replies, "reposts": reposts, "reactions": reactions}),
            )
        })
        .collect()
}

/// `name` / `display_name` per author (hex) from kind:0 events. Newest kind:0 wins.
///
/// Pure — it reads already-fetched events.
pub fn names_by_author(events: &[Event]) -> BTreeMap<String, serde_json::Value> {
    let mut newest: BTreeMap<String, &Event> = BTreeMap::new();
    for event in events.iter().filter(|e| e.kind == Kind::Metadata) {
        let key = event.pubkey.to_hex();
        if newest
            .get(&key)
            .is_none_or(|e| e.created_at < event.created_at)
        {
            newest.insert(key, event);
        }
    }
    newest
        .into_iter()
        .filter_map(|(key, event)| {
            let metadata = Metadata::from_json(&event.content).ok()?;
            Some((
                key,
                serde_json::json!({"name": metadata.name, "display_name": metadata.display_name}),
            ))
        })
        .collect()
}

/// Add the petnames of `authors` to their entries in `profiles`, creating the entry of someone
/// without a kind:0. `petnames` are those of the user's own contact list.
fn add_petnames(
    profiles: &mut BTreeMap<String, serde_json::Value>,
    authors: &[PublicKey],
    petnames: &HashMap<PublicKey, String>,
) {
    for author in authors {
        if let Some(petname) = petnames.get(author) {
            let profile = profiles
                .entry(author.to_hex())
                .or_insert_with(|| serde_json::json!({"name": null, "display_name": null}));
            profile["petname"] = petname.as_str().into();
        }
    }
}

/// Add the requested extras for `notes` to `document` (a JSON object). One relay read per
/// extra; a failed read leaves that extra out rather than failing the listing. `petnames` go
/// into the names; the caller has them from the user's own contact list.
pub async fn add_to(
    client: &Client,
    document: &mut serde_json::Value,
    notes: &[&Event],
    extras: Extras,
    petnames: &HashMap<PublicKey, String>,
) -> Result<()> {
    if extras.names {
        let authors: Vec<PublicKey> = notes
            .iter()
            .map(|e| e.pubkey)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let profiles = if authors.is_empty() {
            Vec::new()
        } else {
            client
                .fetch_events(
                    profile_batch_filter(authors.clone()),
                    Duration::from_secs(10),
                )
                .await
                .map(|events| events.into_iter().collect())
                .unwrap_or_default()
        };
        cache_profiles(&profiles);
        let mut names = names_by_author(&profiles);
        add_petnames(&mut names, &authors, petnames);
        document["profiles"] = serde_json::to_value(names)?;
    }
    if extras.counts {
        let ids: Vec<EventId> = notes.iter().map(|e| e.id).collect();
        let related: Vec<Event> = if ids.is_empty() {
            Vec::new()
        } else {
            client
                .fetch_events(counts_filter(&ids), Duration::from_secs(10))
                .await
                .map(|events| events.into_iter().collect())
                .unwrap_or_default()
        };
        document["counts"] = serde_json::to_value(count_by_note(&ids, &related))?;
    }
    Ok(())
}

/// Best effort: keep what was fetched in the local profile cache, as `profile show` does.
fn cache_profiles(events: &[Event]) {
    let Ok(cache) = CacheDb::open() else {
        return;
    };
    for event in events {
        if let Ok(metadata) = Metadata::from_json(&event.content) {
            let _ = cache.store_profile(
                &event.pubkey.to_hex(),
                metadata.name.as_deref(),
                metadata.display_name.as_deref(),
                metadata.about.as_deref(),
                metadata.picture.as_deref(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signed(keys: &Keys, kind: Kind, content: &str, tags: Vec<Vec<String>>) -> Event {
        let tags = tags
            .into_iter()
            .map(|t| Tag::parse(t).unwrap())
            .collect::<Vec<_>>();
        EventBuilder::new(kind, content)
            .tags(tags)
            .sign_with_keys(keys)
            .unwrap()
    }

    fn e(id: &str, marker: &str) -> Vec<String> {
        vec!["e".into(), id.into(), String::new(), marker.into()]
    }

    #[test]
    fn reply_parent_follows_nip10() {
        let keys = Keys::generate();
        let (root, mid) = ("aa".repeat(32), "bb".repeat(32));
        let marked = signed(
            &keys,
            Kind::TextNote,
            "x",
            vec![e(&root, "root"), e(&mid, "reply")],
        );
        assert_eq!(reply_parent(&marked), Some(mid.clone()));
        let to_root = signed(&keys, Kind::TextNote, "x", vec![e(&root, "root")]);
        assert_eq!(reply_parent(&to_root), Some(root.clone()));
        let positional = signed(
            &keys,
            Kind::TextNote,
            "x",
            vec![
                vec!["e".into(), root.clone()],
                vec!["e".into(), mid.clone()],
            ],
        );
        assert_eq!(reply_parent(&positional), Some(mid));
        let mention_only = signed(&keys, Kind::TextNote, "x", vec![e(&root, "mention")]);
        assert_eq!(reply_parent(&mention_only), None);
    }

    #[test]
    fn counts_split_replies_reposts_and_reactions() {
        let keys = Keys::generate();
        let note = signed(&keys, Kind::TextNote, "note", vec![]);
        let other = EventId::from_hex(&"cc".repeat(32)).unwrap();
        let id = note.id.to_hex();
        let reply = signed(&keys, Kind::TextNote, "re", vec![e(&id, "root")]);
        let deeper = signed(
            &keys,
            Kind::TextNote,
            "re2",
            vec![e(&id, "root"), e(&reply.id.to_hex(), "reply")],
        );
        let repost = signed(&keys, Kind::Repost, "", vec![vec!["e".into(), id.clone()]]);
        let like = signed(
            &keys,
            Kind::Reaction,
            "+",
            vec![vec!["e".into(), id.clone()]],
        );
        let counts = count_by_note(
            &[note.id, other],
            &[reply.clone(), deeper, repost, like.clone(), like],
        );
        assert_eq!(
            counts[&id],
            serde_json::json!({"replies": 1, "reposts": 1, "reactions": 1}),
            "a deeper reply is not a reply to the note, and a duplicate event counts once"
        );
        assert_eq!(
            counts[&other.to_hex()],
            serde_json::json!({"replies": 0, "reposts": 0, "reactions": 0})
        );
    }

    #[test]
    fn names_take_the_newest_profile_per_author() {
        let keys = Keys::generate();
        let old = EventBuilder::new(Kind::Metadata, r#"{"name":"old"}"#)
            .custom_created_at(Timestamp::from_secs(10))
            .sign_with_keys(&keys)
            .unwrap();
        let new = EventBuilder::new(Kind::Metadata, r#"{"name":"alice","display_name":"Alice"}"#)
            .custom_created_at(Timestamp::from_secs(20))
            .sign_with_keys(&keys)
            .unwrap();
        let names = names_by_author(&[new, old]);
        assert_eq!(
            names[&keys.public_key().to_hex()],
            serde_json::json!({"name": "alice", "display_name": "Alice"})
        );
    }

    #[test]
    fn petnames_are_added_to_the_listed_authors() {
        let [alice, bob, carol, dave] = std::array::from_fn(|_| Keys::generate());
        let profile = |keys| signed(keys, Kind::Metadata, r#"{"name":"al"}"#, vec![]);
        let mut names = names_by_author(&[profile(&alice), profile(&carol)]);
        let [alice, bob, carol, dave] = [alice, bob, carol, dave].map(|k| k.public_key());
        let petnames = [(alice, "alice"), (bob, "bob"), (dave, "dave")]
            .map(|(pubkey, name)| (pubkey, name.to_string()));
        add_petnames(&mut names, &[alice, bob, carol], &petnames.into());
        assert_eq!(
            serde_json::to_value(names).unwrap(),
            serde_json::json!({
                alice.to_hex(): {"name": "al", "display_name": null, "petname": "alice"},
                bob.to_hex(): {"name": null, "display_name": null, "petname": "bob"},
                carol.to_hex(): {"name": "al", "display_name": null},
            })
        );
    }

    #[test]
    fn one_filter_carries_every_note_for_counts() {
        let keys = Keys::generate();
        let ids: Vec<EventId> = (0..50)
            .map(|i| signed(&keys, Kind::TextNote, &i.to_string(), vec![]).id)
            .collect();
        let filter = serde_json::to_value(counts_filter(&ids)).unwrap();
        assert_eq!(filter["kinds"], serde_json::json!([1, 6, 7]));
        assert_eq!(filter["#e"].as_array().unwrap().len(), 50);
    }
}
