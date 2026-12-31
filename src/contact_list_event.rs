//! A kind:3 contact list (NIP-02) held as the raw tags it was published with.
//!
//! A kind:3 replaces the previous one, so whatever an update does not carry over is lost.
//! Edits here touch only the `p` tags of the people they are about: relays, petnames, extra
//! elements, other tags, the content and the order stay as they were.
//!
//! `Tag::as_standardized` is not used on purpose: it fails on a `p` tag with an unusual relay
//! and turns some petnames (`speaker`, `host`, ...) into other tag types, which would drop
//! those people from the list.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use nostr_sdk::prelude::*;

/// The longest petname that is written, in characters.
pub const MAX_PETNAME_CHARS: usize = 64;

/// Where NIP-02 puts things: `["p", <pubkey hex>, <relay>, <petname>]`.
const PUBKEY: usize = 1;
const RELAY: usize = 2;
const PETNAME: usize = 3;

const PUBKEY_HEX_LEN: usize = 64;

/// One followed user, and the petname the list gives them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Follow {
    pub pubkey: PublicKey,
    pub petname: Option<String>,
}

impl From<PublicKey> for Follow {
    fn from(pubkey: PublicKey) -> Self {
        Self {
            pubkey,
            petname: None,
        }
    }
}

/// The contents of a kind:3. `Default` is the list of someone who never published one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContactListEvent {
    tags: Vec<Vec<String>>,
    content: String,
    created_at: Option<Timestamp>,
}

/// The pubkey of a `p` tag, read straight from its second element.
fn tag_pubkey(tag: &[String]) -> Option<PublicKey> {
    if tag.first().map(String::as_str) != Some("p") {
        return None;
    }
    let hex = tag.get(PUBKEY)?;
    if hex.len() != PUBKEY_HEX_LEN {
        return None;
    }
    PublicKey::from_hex(hex).ok()
}

/// A petname as it is stored and shown: no control characters, no surrounding whitespace, at
/// most [`MAX_PETNAME_CHARS`] characters. Empty when nothing is left.
pub fn clean_petname(raw: &str) -> String {
    let printable: String = raw.chars().filter(|c| !c.is_control()).collect();
    let cut: String = printable.trim().chars().take(MAX_PETNAME_CHARS).collect();
    cut.trim_end().to_string()
}

impl ContactListEvent {
    pub fn from_event(event: &Event) -> Self {
        Self {
            tags: event
                .tags
                .iter()
                .map(|tag| tag.as_slice().to_vec())
                .collect(),
            content: event.content.clone(),
            created_at: Some(event.created_at),
        }
    }

    /// Everyone on the list, once each, in list order.
    pub fn follows(&self) -> Vec<Follow> {
        let mut follows: Vec<Follow> = Vec::new();
        let mut index: HashMap<PublicKey, usize> = HashMap::new();
        for tag in &self.tags {
            let Some(pubkey) = tag_pubkey(tag) else {
                continue;
            };
            let petname = tag
                .get(PETNAME)
                .map(|raw| clean_petname(raw))
                .filter(|name| !name.is_empty());
            match index.get(&pubkey) {
                Some(&at) => {
                    if follows[at].petname.is_none() {
                        follows[at].petname = petname;
                    }
                }
                None => {
                    index.insert(pubkey, follows.len());
                    follows.push(Follow { pubkey, petname });
                }
            }
        }
        follows
    }

    pub fn pubkeys(&self) -> Vec<PublicKey> {
        self.follows().into_iter().map(|f| f.pubkey).collect()
    }

    /// The people who have a petname.
    pub fn petnames(&self) -> HashMap<PublicKey, String> {
        self.follows()
            .into_iter()
            .filter_map(|f| Some((f.pubkey, f.petname?)))
            .collect()
    }

    pub fn contains(&self, pubkey: &PublicKey) -> bool {
        self.tags
            .iter()
            .any(|tag| tag_pubkey(tag).as_ref() == Some(pubkey))
    }

    /// Append a `p` tag. The caller checks that the user is not on the list yet.
    pub fn push(&mut self, follow: &Follow) {
        self.tags
            .push(vec!["p".to_string(), follow.pubkey.to_hex()]);
        if let Some(name) = &follow.petname {
            self.set_petname(&follow.pubkey, name);
        }
    }

    /// Drop every `p` tag of these users.
    pub fn remove(&mut self, pubkeys: &HashSet<PublicKey>) {
        self.tags
            .retain(|tag| !tag_pubkey(tag).is_some_and(|pubkey| pubkeys.contains(&pubkey)));
    }

    /// Give every `p` tag of `pubkey` this petname (empty removes it). Returns whether a tag
    /// changed.
    pub fn set_petname(&mut self, pubkey: &PublicKey, petname: &str) -> bool {
        let mut changed = false;
        for tag in &mut self.tags {
            if tag_pubkey(tag).as_ref() != Some(pubkey)
                || tag.get(PETNAME).map_or("", String::as_str) == petname
            {
                continue;
            }
            changed = true;
            if tag.len() <= PETNAME {
                tag.resize(PETNAME + 1, String::new());
            }
            tag[PETNAME] = petname.to_string();
            // Without a petname the tag ends at the last element that says something, unless
            // it carries elements NIP-02 does not define.
            if petname.is_empty() && tag.len() == PETNAME + 1 {
                tag.truncate(PETNAME);
                if tag[RELAY].is_empty() {
                    tag.truncate(RELAY);
                }
            }
        }
        changed
    }

    /// The event that replaces this list. Its `created_at` is always later than the list it
    /// was read from, or relays would keep the old one.
    pub fn to_builder(&self, now: Timestamp) -> Result<EventBuilder> {
        let tags = self
            .tags
            .iter()
            .map(Tag::parse)
            .collect::<Result<Vec<_>, _>>()?;
        let created_at = match self.created_at {
            Some(previous) => now.max(previous + 1u64),
            None => now,
        };
        Ok(EventBuilder::new(Kind::ContactList, &self.content)
            .tags(tags)
            // The builder drops `p` tags pointing at the author otherwise.
            .allow_self_tagging()
            .custom_created_at(created_at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pubkey() -> PublicKey {
        Keys::generate().public_key()
    }

    fn list_of(tags: Vec<Vec<String>>) -> ContactListEvent {
        ContactListEvent {
            tags,
            content: String::new(),
            created_at: None,
        }
    }

    fn p(pubkey: &PublicKey, rest: &[&str]) -> Vec<String> {
        let mut tag = vec!["p".to_string(), pubkey.to_hex()];
        tag.extend(rest.iter().map(|s| s.to_string()));
        tag
    }

    /// People `as_standardized` loses: a bad relay, a petname that is also a live-event
    /// marker, and more than four elements.
    #[test]
    fn unusual_p_tags_are_still_follows() {
        let people: Vec<PublicKey> = (0..4).map(|_| pubkey()).collect();
        let list = list_of(vec![
            p(&people[0], &["not a relay url", "alice"]),
            p(&people[1], &["wss://relay.example", "speaker"]),
            p(&people[2], &["", "carol", "extra"]),
            vec!["p".into(), "npub1notHex".into()],
            vec!["t".into(), people[3].to_hex()],
            p(&people[3], &[]),
        ]);
        assert_eq!(list.pubkeys(), people);
        let petnames = list.petnames();
        assert_eq!(petnames[&people[0]], "alice");
        assert_eq!(petnames[&people[1]], "speaker");
        assert_eq!(petnames[&people[2]], "carol");
        assert!(!petnames.contains_key(&people[3]));
    }

    #[test]
    fn a_repeated_user_is_one_follow() {
        let alice = pubkey();
        let list = list_of(vec![p(&alice, &[]), p(&alice, &["", "alice"])]);
        assert_eq!(
            list.follows(),
            vec![Follow {
                pubkey: alice,
                petname: Some("alice".into())
            }]
        );
    }

    #[test]
    fn setting_a_petname_keeps_the_relay_and_extra_elements() {
        let alice = pubkey();
        let bob = pubkey();
        let mut list = list_of(vec![
            p(&alice, &[]),
            p(&bob, &["wss://bob.example"]),
            p(&alice, &["wss://alice.example"]),
            p(&alice, &["", "old", "extra"]),
        ]);
        assert!(list.set_petname(&alice, "alice"));
        assert_eq!(
            list.tags,
            vec![
                p(&alice, &["", "alice"]),
                p(&bob, &["wss://bob.example"]),
                p(&alice, &["wss://alice.example", "alice"]),
                p(&alice, &["", "alice", "extra"]),
            ]
        );
        assert!(!list.set_petname(&alice, "alice"), "already set");
    }

    #[test]
    fn removing_a_petname_keeps_the_relay_and_extra_elements() {
        let alice = pubkey();
        let mut list = list_of(vec![
            p(&alice, &["", "alice"]),
            p(&alice, &["wss://alice.example", "alice"]),
            p(&alice, &["", "alice", "extra"]),
        ]);
        assert!(list.set_petname(&alice, ""));
        assert_eq!(
            list.tags,
            vec![
                p(&alice, &[]),
                p(&alice, &["wss://alice.example"]),
                p(&alice, &["", "", "extra"]),
            ]
        );
        assert!(!list.set_petname(&alice, ""), "nothing left to remove");
    }

    #[test]
    fn petnames_are_cleaned_and_cut() {
        assert_eq!(clean_petname("  al\u{1b}i\nce \t"), "alice");
        assert_eq!(clean_petname(" \n "), "");
        assert_eq!(clean_petname(&"あ".repeat(70)), "あ".repeat(64));
        let space_at_the_cut = format!("{} b", "a".repeat(MAX_PETNAME_CHARS - 1));
        assert_eq!(
            clean_petname(&space_at_the_cut),
            "a".repeat(MAX_PETNAME_CHARS - 1)
        );
    }

    #[test]
    fn the_replacement_is_always_newer_and_keeps_self_tags_and_content() {
        let me = Keys::generate();
        let tags = [p(&me.public_key(), &["", "me"]), vec!["-".to_string()]];
        let signed = |created_at: u64| {
            EventBuilder::new(Kind::ContactList, "{\"wss://relay.example\":{}}")
                .tags(tags.iter().map(|t| Tag::parse(t).unwrap()))
                .allow_self_tagging()
                .custom_created_at(Timestamp::from(created_at))
                .sign_with_keys(&me)
                .unwrap()
        };
        for (previous, now, expected) in
            [(1000, 2000, 2000), (2000, 2000, 2001), (3000, 2000, 3001)]
        {
            let published = ContactListEvent::from_event(&signed(previous))
                .to_builder(Timestamp::from(now))
                .unwrap()
                .sign_with_keys(&me)
                .unwrap();
            assert_eq!(published.created_at, Timestamp::from(expected));
            assert_eq!(published.content, "{\"wss://relay.example\":{}}");
            let raw: Vec<&[String]> = published.tags.iter().map(|t| t.as_slice()).collect();
            assert_eq!(raw, tags.iter().map(Vec::as_slice).collect::<Vec<_>>());
        }
    }
}
