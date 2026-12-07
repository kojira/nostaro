//! The other notes a kind:1 points at: the reply parent and thread root (NIP-10) and the
//! notes it quotes (NIP-18 `q` tags, NIP-21 `nostr:note…` / `nostr:nevent…` in the content).

use nostr_sdk::prelude::*;

use crate::read_extras::reply_parent;

/// Why a note is referenced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Parent,
    Root,
    Quote,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Parent => "parent",
            Role::Root => "root",
            Role::Quote => "quote",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub role: Role,
    /// Lowercase hex event id.
    pub id: String,
}

/// The thread root (NIP-10): the `e` tag marked `root`, else (positional scheme) the first `e`
/// tag. `None` for a note that is not a reply.
pub fn thread_root(event: &Event) -> Option<String> {
    let e_tags: Vec<&[String]> = event
        .tags
        .iter()
        .map(|tag| tag.as_slice())
        .filter(|tag| tag.len() >= 2 && tag[0] == "e")
        .collect();
    let marked = e_tags
        .iter()
        .any(|tag| tag.get(3).is_some_and(|m| !m.is_empty()));
    let root = if marked {
        e_tags
            .iter()
            .find(|tag| tag.get(3).map(String::as_str) == Some("root"))?
    } else {
        e_tags.first()?
    };
    Some(root[1].to_lowercase())
}

/// The quoted notes, in order of appearance: `q` tags, then `nostr:note1…` / `nostr:nevent1…`
/// in the content. Duplicates are listed once.
pub fn quoted(event: &Event) -> Vec<String> {
    let mut ids = Vec::new();
    let mut push = |id: String| {
        if !ids.contains(&id) {
            ids.push(id);
        }
    };
    for tag in event.tags.iter().map(|tag| tag.as_slice()) {
        if tag.len() >= 2 && tag[0] == "q" {
            if let Ok(id) = EventId::from_hex(&tag[1]) {
                push(id.to_hex());
            }
        }
    }
    for id in content_event_ids(&event.content) {
        push(id);
    }
    ids
}

/// `nostr:note1…` / `nostr:nevent1…` URIs in a text, as hex ids.
pub fn content_event_ids(content: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut rest = content;
    while let Some(start) = rest.find("nostr:") {
        let after = &rest[start + "nostr:".len()..];
        let end = after
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(after.len());
        let token = &after[..end];
        let id = if token.starts_with("note1") {
            EventId::from_bech32(token).ok()
        } else if token.starts_with("nevent1") {
            Nip19Event::from_bech32(token).ok().map(|e| e.event_id)
        } else {
            None
        };
        if let Some(id) = id {
            ids.push(id.to_hex());
        }
        rest = &after[end..];
    }
    ids
}

/// Every reference of a note: parent, root (when it differs from the parent), quotes.
pub fn references(event: &Event) -> Vec<Reference> {
    let mut out = Vec::new();
    let parent = reply_parent(event);
    if let Some(id) = &parent {
        out.push(Reference {
            role: Role::Parent,
            id: id.clone(),
        });
    }
    if let Some(root) = thread_root(event).filter(|root| Some(root) != parent.as_ref()) {
        out.push(Reference {
            role: Role::Root,
            id: root,
        });
    }
    for id in quoted(event) {
        out.push(Reference {
            role: Role::Quote,
            id,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(content: &str, tags: Vec<Vec<String>>) -> Event {
        let tags = tags
            .into_iter()
            .map(|t| Tag::parse(t).unwrap())
            .collect::<Vec<_>>();
        EventBuilder::text_note(content)
            .tags(tags)
            .sign_with_keys(&Keys::generate())
            .unwrap()
    }

    fn marked(id: &str, marker: &str) -> Vec<String> {
        vec!["e".into(), id.into(), String::new(), marker.into()]
    }

    #[test]
    fn parent_root_and_quotes_are_found() {
        let (root, parent, q1, q2) = (
            "aa".repeat(32),
            "bb".repeat(32),
            "cc".repeat(32),
            "dd".repeat(32),
        );
        let q2_nevent = Nip19Event::new(EventId::from_hex(&q2).unwrap())
            .to_bech32()
            .unwrap();
        let q1_note = EventId::from_hex(&q1).unwrap().to_bech32().unwrap();
        let event = note(
            &format!("see nostr:{q2_nevent}, and nostr:{q1_note}."),
            vec![
                marked(&root, "root"),
                marked(&parent, "reply"),
                vec!["q".into(), q1.clone()],
            ],
        );
        assert_eq!(
            references(&event),
            vec![
                Reference {
                    role: Role::Parent,
                    id: parent
                },
                Reference {
                    role: Role::Root,
                    id: root
                },
                Reference {
                    role: Role::Quote,
                    id: q1
                },
                Reference {
                    role: Role::Quote,
                    id: q2
                },
            ]
        );
    }

    #[test]
    fn a_direct_reply_to_the_root_lists_it_once() {
        let root = "aa".repeat(32);
        let event = note("hi", vec![marked(&root, "root")]);
        assert_eq!(
            references(&event),
            vec![Reference {
                role: Role::Parent,
                id: root
            }]
        );
    }

    #[test]
    fn a_plain_note_has_no_references() {
        assert!(references(&note("just text nostr:npub1x", vec![])).is_empty());
    }
}
