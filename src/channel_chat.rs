//! NIP-28 public chat (kind:42 channel messages).
//!
//! - [`channel_of`]: the channel a kind:42 belongs to (its `e` tag marked `root`; NIP-28 also
//!   allows the deprecated positional form, where the first `e` tag is the channel).
//! - [`channel_reply_tags`]: tags of a kind:42 answering another kind:42 in the same channel:
//!   `e <channel> "" root`, `e <target> "" reply`, `p <target author>`.
//! - [`channel_name`]: the room name from the kind:40 creation event, overridden by the
//!   creator's newest kind:41 metadata (NIP-28: clients only honour kind:41 from the creator).

use std::time::Duration;

use anyhow::{bail, Result};
use nostr_sdk::prelude::*;

/// The channel (kind:40 event id) a kind:42 message belongs to, or `None` for other kinds or
/// a message without a usable `e` tag.
pub fn channel_of(event: &Event) -> Option<EventId> {
    if event.kind != Kind::ChannelMessage {
        return None;
    }
    let e_tags: Vec<&[String]> = event
        .tags
        .iter()
        .map(|tag| tag.as_slice())
        .filter(|tag| tag.len() >= 2 && tag[0] == "e" && EventId::from_hex(&tag[1]).is_ok())
        .collect();
    let root = e_tags
        .iter()
        .find(|tag| tag.get(3).map(String::as_str) == Some("root"))
        .or_else(|| e_tags.first())?;
    EventId::from_hex(&root[1]).ok()
}

/// Tags of a kind:42 reply to `target` (itself a kind:42) in the target's channel.
pub fn channel_reply_tags(target: &Event) -> Result<Vec<Tag>> {
    let Some(channel) = channel_of(target) else {
        bail!(
            "cannot reply in a public chat to a kind:{} event without a channel `e` tag",
            target.kind.as_u16()
        );
    };
    Ok(vec![
        Tag::parse(["e", &channel.to_hex(), "", "root"])?,
        Tag::parse(["e", &target.id.to_hex(), "", "reply"])?,
        Tag::parse(["p", &target.pubkey.to_hex()])?,
    ])
}

/// The room name in a kind:40 / kind:41 content (`{"name": ...}`), if present and non-blank.
pub fn name_in_metadata(content: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(content).ok()?;
    let name = value.get("name")?.as_str()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Pick the current name: the newest kind:41 from the creator wins over the kind:40.
pub fn pick_channel_name(creation: &Event, updates: &[Event]) -> Option<String> {
    updates
        .iter()
        .filter(|u| u.kind == Kind::ChannelMetadata && u.pubkey == creation.pubkey)
        .filter_map(|u| name_in_metadata(&u.content).map(|name| (u.created_at, name)))
        .max_by_key(|(at, _)| *at)
        .map(|(_, name)| name)
        .or_else(|| name_in_metadata(&creation.content))
}

/// Look the room name up on the relays. `None` when the kind:40 cannot be found in time.
pub async fn channel_name(client: &Client, channel: &EventId, timeout: Duration) -> Option<String> {
    let creation = client
        .fetch_events(
            Filter::new().id(*channel).kind(Kind::ChannelCreation),
            timeout,
        )
        .await
        .ok()?
        .into_iter()
        .next()?;
    let updates: Vec<Event> = client
        .fetch_events(
            Filter::new()
                .kind(Kind::ChannelMetadata)
                .event(*channel)
                .author(creation.pubkey),
            timeout,
        )
        .await
        .map(|events| events.into_iter().collect())
        .unwrap_or_default();
    pick_channel_name(&creation, &updates)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CH: &str = "a2106aba9d49aabae4d2c89815fa09dc48d42dbe96ad8deca05f628ade30a185";
    const OTHER: &str = "a5511926bc287c529c09fa61554d392ae4338a6e8a5a0c74d2e23266f4367185";

    fn event(keys: &Keys, kind: Kind, content: &str, tags: Vec<Vec<&str>>) -> Event {
        let tags = tags
            .into_iter()
            .map(|t| Tag::parse(t).unwrap())
            .collect::<Vec<_>>();
        EventBuilder::new(kind, content)
            .tags(tags)
            .sign_with_keys(keys)
            .unwrap()
    }

    fn strings(tags: &[Tag]) -> Vec<Vec<String>> {
        tags.iter().map(|t| t.as_slice().to_vec()).collect()
    }

    #[test]
    fn channel_is_the_root_marked_e_tag() {
        let k = Keys::generate();
        let msg = event(
            &k,
            Kind::ChannelMessage,
            "hi",
            vec![vec!["e", OTHER, "", "reply"], vec!["e", CH, "", "root"]],
        );
        assert_eq!(channel_of(&msg).unwrap().to_hex(), CH);
    }

    #[test]
    fn unmarked_channel_message_uses_the_first_e_tag() {
        let k = Keys::generate();
        let msg = event(&k, Kind::ChannelMessage, "hi", vec![vec!["e", CH]]);
        assert_eq!(channel_of(&msg).unwrap().to_hex(), CH);
    }

    #[test]
    fn non_channel_kinds_have_no_channel() {
        let k = Keys::generate();
        let note = event(&k, Kind::TextNote, "hi", vec![vec!["e", CH, "", "root"]]);
        assert!(channel_of(&note).is_none());
    }

    #[test]
    fn channel_reply_points_at_the_channel_and_the_target() {
        let k = Keys::generate();
        let msg = event(
            &k,
            Kind::ChannelMessage,
            "hi",
            vec![vec!["e", CH, "wss://r.example/", "root"]],
        );
        let tags = strings(&channel_reply_tags(&msg).unwrap());
        assert_eq!(
            tags,
            vec![
                vec!["e".to_string(), CH.into(), String::new(), "root".into()],
                vec![
                    "e".to_string(),
                    msg.id.to_hex(),
                    String::new(),
                    "reply".into()
                ],
                vec!["p".to_string(), k.public_key().to_hex()],
            ]
        );
    }

    #[test]
    fn channel_reply_without_channel_is_refused() {
        let k = Keys::generate();
        let msg = event(&k, Kind::ChannelMessage, "hi", vec![]);
        assert!(channel_reply_tags(&msg).is_err());
    }

    #[test]
    fn newest_creator_metadata_overrides_the_creation_name() {
        let creator = Keys::generate();
        let stranger = Keys::generate();
        let creation = event(
            &creator,
            Kind::ChannelCreation,
            r#"{"name":"old room"}"#,
            vec![],
        );
        let older = EventBuilder::new(Kind::ChannelMetadata, r#"{"name":"mid"}"#)
            .custom_created_at(Timestamp::from(100))
            .sign_with_keys(&creator)
            .unwrap();
        let newer = EventBuilder::new(Kind::ChannelMetadata, r#"{"name":"new room"}"#)
            .custom_created_at(Timestamp::from(200))
            .sign_with_keys(&creator)
            .unwrap();
        let hijack = EventBuilder::new(Kind::ChannelMetadata, r#"{"name":"spam"}"#)
            .custom_created_at(Timestamp::from(300))
            .sign_with_keys(&stranger)
            .unwrap();
        assert_eq!(
            pick_channel_name(&creation, &[older, hijack, newer]).as_deref(),
            Some("new room")
        );
        assert_eq!(
            pick_channel_name(&creation, &[]).as_deref(),
            Some("old room")
        );
    }

    #[test]
    fn blank_or_missing_names_are_none() {
        assert!(name_in_metadata(r#"{"name":"  "}"#).is_none());
        assert!(name_in_metadata(r#"{"about":"x"}"#).is_none());
        assert!(name_in_metadata("not json").is_none());
    }
}
