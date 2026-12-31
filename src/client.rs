use anyhow::{bail, Result};
use nostr_sdk::prelude::*;
use std::collections::HashMap;
use std::time::Duration;

use crate::config::NostaroConfig;
use crate::contact_list_event::ContactListEvent;
use crate::relay_answers;

pub async fn create_client(keys: &Keys, config: &NostaroConfig) -> Result<Client> {
    create_client_with_relay_list(keys, &config.active_relays()).await
}

/// Build a client connected only to the given relays, ignoring the config's relay list.
///
/// Used by `watch --relay <url>` so callers (e.g. OpenCrab) can pin the exact relay set
/// without it being overridden by whatever is in the account's config.toml.
pub async fn create_client_with_relay_list(keys: &Keys, relay_urls: &[String]) -> Result<Client> {
    // The SDK silently drops events over its own limits. A contact list lost that way looks
    // like no contact list, so its event limits are off for kind:3.
    let mut limits = RelayLimits::default();
    limits.events = limits
        .events
        .set_max_size_per_kind(Kind::ContactList, None)
        .set_max_num_tags_per_kind(Kind::ContactList, None);
    let client = Client::builder()
        .signer(keys.clone())
        .opts(Options::new().relay_limits(limits))
        .build();

    for relay in relay_urls {
        client.add_relay(relay).await?;
    }

    client.connect().await;

    Ok(client)
}

/// Turn the per-relay outcome of a publish into warnings, or an error when the
/// event reached nobody.
///
/// `send_event_builder` answers `Ok` even when **every** relay rejected the
/// event — the refusals only appear in `Output::failed` — so without this check
/// nostaro reports success for an event nobody stored. That is a realistic
/// outcome for a large kind:3, since relays enforce event-size and tag-count
/// limits.
pub fn check_publish_output<T>(output: &Output<T>) -> Result<()>
where
    T: std::fmt::Debug,
{
    for (relay, reason) in &output.failed {
        eprintln!("Warning: {} rejected the event: {}", relay, reason);
    }

    if output.success.is_empty() {
        if output.failed.is_empty() {
            bail!("no relay accepted the event (no relay answered)");
        }
        let reasons: Vec<String> = output
            .failed
            .iter()
            .map(|(relay, reason)| format!("{}: {}", relay, reason))
            .collect();
        bail!("no relay accepted the event ({})", reasons.join("; "));
    }

    Ok(())
}

/// Publish an event and confirm at least one relay accepted it.
pub async fn publish(client: &Client, builder: EventBuilder) -> Result<Output<EventId>> {
    let output = client.send_event_builder(builder).await?;
    check_publish_output(&output)?;
    Ok(output)
}

/// Publish a text note and return the id of the event that was published.
///
/// Returns the id (rather than `()`) so callers can report it — issue #18: a
/// consumer such as OpenCrab's nostr-gateway needs the id of its own note.
pub async fn post_note(client: &Client, content: &str) -> Result<EventId> {
    let builder = EventBuilder::text_note(content);
    let output = publish(client, builder).await?;
    Ok(*output.id())
}

/// Publish a reply and return the id of the new event. See [`post_note`] for why the id is
/// returned. A NIP-28 public chat message (kind:42) is answered with a kind:42 in the same
/// channel (see [`crate::channel_chat`]); anything else gets a kind:1 with NIP-10 e/p tags
/// (see [`crate::reply_tags`]).
pub async fn reply_note(client: &Client, reply_to: &Event, content: &str) -> Result<EventId> {
    let builder = if reply_to.kind == Kind::ChannelMessage {
        EventBuilder::new(Kind::ChannelMessage, content)
            .tags(crate::channel_chat::channel_reply_tags(reply_to)?)
    } else {
        EventBuilder::text_note(content).tags(crate::reply_tags::reply_tags(reply_to)?)
    };
    let output = publish(client, builder).await?;
    Ok(*output.id())
}

pub async fn repost_event(client: &Client, event: &Event) -> Result<()> {
    let builder = EventBuilder::repost(event, None);
    publish(client, builder).await?;
    Ok(())
}

/// The filter behind the global timeline: the newest kind:1, **with no author
/// constraint at all**.
///
/// Pure — it takes a limit and builds a filter, it talks to no relay.
pub fn global_timeline_filter(limit: usize) -> Filter {
    Filter::new().kind(Kind::TextNote).limit(limit)
}

/// The global timeline is built from a limit and nothing else: no
/// `&[PublicKey]`, no `&Client`, no `async`. This pins that shape — narrowing
/// the global feed back to a follow set means `global_timeline_filter` has to
/// take authors, and this line stops compiling. If you are here because of that
/// error, you are turning "what is happening on the relay" back into "what the
/// people I already follow said", which is the gap #10 exists to close.
const _: fn(usize) -> Filter = global_timeline_filter;

/// The `created_at` bounds of a read, for paging (NIP-01 `since` / `until`, both inclusive).
///
/// `until` is the cursor of a newest-first listing: pass the oldest `created_at` of the
/// previous page minus one to get the page after it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Window {
    pub since: Option<u64>,
    pub until: Option<u64>,
}

impl Window {
    /// The filter with this window's bounds added (unchanged when both are unset).
    pub fn apply(self, mut filter: Filter) -> Filter {
        if let Some(since) = self.since {
            filter = filter.since(Timestamp::from_secs(since));
        }
        if let Some(until) = self.until {
            filter = filter.until(Timestamp::from_secs(until));
        }
        filter
    }
}

pub async fn fetch_timeline(client: &Client, limit: usize, window: Window) -> Result<Vec<Event>> {
    let events = client
        .fetch_events(
            window.apply(global_timeline_filter(limit)),
            Duration::from_secs(10),
        )
        .await?;
    let mut events: Vec<Event> = events.into_iter().collect();
    events.sort_by_key(|e| std::cmp::Reverse(e.created_at));
    Ok(events)
}

/// The filter behind the follow-based timeline: the newest kind:1 **from these
/// authors**. The counterpart of [`global_timeline_filter`].
pub fn timeline_filter_for_authors(authors: &[PublicKey], limit: usize) -> Filter {
    Filter::new()
        .kind(Kind::TextNote)
        .authors(authors.to_vec())
        .limit(limit)
}

pub async fn fetch_timeline_for_authors(
    client: &Client,
    authors: &[PublicKey],
    limit: usize,
    window: Window,
) -> Result<Vec<Event>> {
    let filter = window.apply(timeline_filter_for_authors(authors, limit));
    let events = client.fetch_events(filter, Duration::from_secs(10)).await?;
    let mut events: Vec<Event> = events.into_iter().collect();
    events.sort_by_key(|e| std::cmp::Reverse(e.created_at));
    Ok(events)
}

pub async fn search_notes(
    client: &Client,
    query: &str,
    limit: usize,
    window: Window,
) -> Result<Vec<Event>> {
    let filter = window.apply(
        Filter::new()
            .kind(Kind::TextNote)
            .search(query)
            .limit(limit),
    );
    let events = client.fetch_events(filter, Duration::from_secs(10)).await?;
    let mut events: Vec<Event> = events.into_iter().collect();
    events.sort_by_key(|e| std::cmp::Reverse(e.created_at));
    Ok(events)
}

pub async fn fetch_profile(client: &Client, pubkey: &PublicKey) -> Result<Option<Metadata>> {
    fetch_profile_with_timeout(client, pubkey, Duration::from_secs(10)).await
}

pub async fn fetch_profile_with_timeout(
    client: &Client,
    pubkey: &PublicKey,
    timeout: Duration,
) -> Result<Option<Metadata>> {
    let metadata = client.fetch_metadata(*pubkey, timeout).await?;
    Ok(metadata)
}

pub async fn set_metadata(client: &Client, metadata: &Metadata) -> Result<()> {
    let output = client.set_metadata(metadata).await?;
    check_publish_output(&output)?;
    Ok(())
}

const CONTACT_LIST_TIMEOUT: Duration = Duration::from_secs(10);

fn contact_list_filter(pubkey: &PublicKey) -> Filter {
    Filter::new()
        .kind(Kind::ContactList)
        .author(*pubkey)
        .limit(1)
}

/// The author's latest kind:3 contact-list event, if any: the newest `created_at` among the
/// relays' copies, and the smallest id when they tie (NIP-01).
///
/// For showing only: `None` also covers relays that did not answer. Updates start from
/// [`fetch_own_contact_list`].
pub async fn fetch_contact_list(client: &Client, pubkey: &PublicKey) -> Result<Option<Event>> {
    let events = client
        .fetch_events(contact_list_filter(pubkey), CONTACT_LIST_TIMEOUT)
        .await?;
    // `Events` is ordered newest first, then by id.
    Ok(events.first_owned())
}

/// The petnames on the user's own contact list, for showing. Empty when the list could not be
/// read: a listing does not fail over the names next to it.
pub async fn fetch_own_petnames(client: &Client, own: &PublicKey) -> HashMap<PublicKey, String> {
    match fetch_contact_list(client, own).await {
        Ok(Some(event)) => ContactListEvent::from_event(&event).petnames(),
        _ => HashMap::new(),
    }
}

/// The user's own contact list, or an error when it could not be read. Every update starts
/// from this.
///
/// Publishing a kind:3 replaces the whole list, so "no list" is only believed when every
/// relay said so. A list that was found is used even if some relays did not answer, with a
/// warning on stderr.
pub async fn fetch_own_contact_list(
    client: &Client,
    pubkey: &PublicKey,
) -> Result<ContactListEvent> {
    let filter = contact_list_filter(pubkey);
    let answers = relay_answers::ask_every_relay(client, &filter, CONTACT_LIST_TIMEOUT).await;
    let failures = relay_answers::failures(&answers);
    match relay_answers::current_version(&answers) {
        Some(event) => {
            for failure in failures {
                eprintln!("Warning: follow list not read from {failure}");
            }
            Ok(ContactListEvent::from_event(event))
        }
        None if answers.is_empty() => bail!("no relay to read the follow list from"),
        None if failures.is_empty() => Ok(ContactListEvent::default()),
        None => bail!(
            "could not read the follow list; not taking it for an empty one ({})",
            failures.join("; ")
        ),
    }
}

pub async fn fetch_followers(client: &Client, pubkey: &PublicKey) -> Result<Vec<PublicKey>> {
    let filter = Filter::new().kind(Kind::ContactList).pubkey(*pubkey);

    let events: Vec<Event> = client
        .fetch_events(filter, Duration::from_secs(15))
        .await?
        .into_iter()
        .collect();

    // Deduplicate by author: keep only the latest ContactList per author
    let mut latest: HashMap<PublicKey, Timestamp> = HashMap::new();
    for event in &events {
        let entry = latest.entry(event.pubkey).or_insert(event.created_at);
        if event.created_at > *entry {
            *entry = event.created_at;
        }
    }

    // Collect only authors whose latest ContactList still contains the target pubkey
    let mut followers = Vec::new();
    for event in &events {
        if Some(&event.created_at) == latest.get(&event.pubkey) {
            let has_target = ContactListEvent::from_event(event).contains(pubkey);
            if has_target {
                followers.push(event.pubkey);
            }
        }
    }

    Ok(followers)
}

/// Publish `list` as the kind:3 that replaces the one it was read from.
pub async fn publish_contact_list(client: &Client, list: &ContactListEvent) -> Result<()> {
    publish(client, list.to_builder(Timestamp::now())?).await?;
    Ok(())
}

pub async fn fetch_event_by_id(client: &Client, event_id: &EventId) -> Result<Option<Event>> {
    let filter = Filter::new().id(*event_id);

    let events = client.fetch_events(filter, Duration::from_secs(10)).await?;

    Ok(events.into_iter().next())
}

/// Fetch several events in one read (one filter with every id). Missing ids are simply absent.
pub async fn fetch_events_by_ids(client: &Client, ids: &[EventId]) -> Result<Vec<Event>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let filter = Filter::new().ids(ids.iter().copied());
    let events = client.fetch_events(filter, Duration::from_secs(10)).await?;
    Ok(events.into_iter().collect())
}

/// The filter for the kind:1 replies to any of `ids` (every note with an `e` tag to them).
pub fn replies_filter(ids: &[EventId], limit: usize) -> Filter {
    Filter::new()
        .kind(Kind::TextNote)
        .events(ids.iter().copied())
        .limit(limit)
}

/// The kind:1 replies to any of `ids`, oldest first (the order a thread is read in).
pub async fn fetch_replies(client: &Client, ids: &[EventId], limit: usize) -> Result<Vec<Event>> {
    if ids.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let events = client
        .fetch_events(replies_filter(ids, limit), Duration::from_secs(10))
        .await?;
    let mut events: Vec<Event> = events.into_iter().collect();
    events.sort_by_key(|e| e.created_at);
    Ok(events)
}

pub async fn send_dm(client: &Client, receiver: PublicKey, message: &str) -> Result<()> {
    let output = client.send_private_msg(receiver, message, []).await?;
    check_publish_output(&output)?;
    Ok(())
}

pub async fn send_dm_nip04(
    client: &Client,
    keys: &Keys,
    receiver: PublicKey,
    message: &str,
) -> Result<()> {
    use nostr_sdk::nips::nip04;

    let encrypted = nip04::encrypt(keys.secret_key(), &receiver, message)?;
    let tags = vec![Tag::public_key(receiver)];
    let builder = EventBuilder::new(Kind::EncryptedDirectMessage, encrypted).tags(tags);
    publish(client, builder).await?;
    Ok(())
}

pub async fn fetch_gift_wraps(
    client: &Client,
    pubkey: &PublicKey,
    limit: usize,
) -> Result<Vec<Event>> {
    let filter = Filter::new()
        .kind(Kind::GiftWrap)
        .pubkey(*pubkey)
        .limit(limit);
    let events = client.fetch_events(filter, Duration::from_secs(15)).await?;
    Ok(events.into_iter().collect())
}

pub async fn fetch_nip04_dms(
    client: &Client,
    pubkey: &PublicKey,
    limit: usize,
) -> Result<Vec<Event>> {
    // Fetch DMs where user is author or recipient
    let filter_sent = Filter::new()
        .kind(Kind::EncryptedDirectMessage)
        .author(*pubkey)
        .limit(limit);

    let filter_received = Filter::new()
        .kind(Kind::EncryptedDirectMessage)
        .pubkey(*pubkey)
        .limit(limit);

    let mut all_events = Vec::new();

    let sent = client
        .fetch_events(filter_sent, Duration::from_secs(10))
        .await?;
    all_events.extend(sent);

    let received = client
        .fetch_events(filter_received, Duration::from_secs(10))
        .await?;
    all_events.extend(received);

    // Remove duplicates and sort by timestamp
    all_events.sort_by_key(|e| std::cmp::Reverse(e.created_at));
    all_events.dedup_by(|a, b| a.id == b.id);

    Ok(all_events)
}

pub async fn fetch_channels(client: &Client, limit: usize) -> Result<Vec<Event>> {
    let filter = Filter::new().kind(Kind::ChannelCreation).limit(limit);
    let events = client.fetch_events(filter, Duration::from_secs(10)).await?;
    let mut events: Vec<Event> = events.into_iter().collect();
    events.sort_by_key(|e| std::cmp::Reverse(e.created_at));
    Ok(events)
}

pub async fn fetch_channel_messages(
    client: &Client,
    channel_id: &EventId,
    limit: usize,
) -> Result<Vec<Event>> {
    let filter = Filter::new()
        .kind(Kind::ChannelMessage)
        .event(*channel_id)
        .limit(limit);
    let events = client.fetch_events(filter, Duration::from_secs(10)).await?;
    let mut events: Vec<Event> = events.into_iter().collect();
    events.sort_by_key(|e| e.created_at);
    Ok(events)
}

pub async fn create_channel(client: &Client, content: &str) -> Result<EventId> {
    let builder = EventBuilder::new(Kind::ChannelCreation, content);
    let output = publish(client, builder).await?;
    Ok(*output.id())
}

pub async fn edit_channel(
    client: &Client,
    channel_id: &EventId,
    content: &str,
    relay_url: &str,
) -> Result<()> {
    let ch_hex = channel_id.to_hex();
    let tags = vec![Tag::parse(["e", &ch_hex, relay_url])?];
    let builder = EventBuilder::new(Kind::ChannelMetadata, content).tags(tags);
    publish(client, builder).await?;
    Ok(())
}

pub async fn post_channel_message(
    client: &Client,
    channel_id: &EventId,
    content: &str,
) -> Result<()> {
    let ch_hex = channel_id.to_hex();
    let tags = vec![Tag::parse(["e", &ch_hex, "", "root"])?];
    let builder = EventBuilder::new(Kind::ChannelMessage, content).tags(tags);
    publish(client, builder).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole point of the global timeline: no author constraint, so the
    /// relay is free to answer with anyone — including people the user does not
    /// follow.
    #[test]
    fn global_timeline_filter_does_not_narrow_by_author() {
        let filter = global_timeline_filter(20);
        assert!(
            filter.authors.is_none(),
            "the global timeline must not carry an author list: {:?}",
            filter.authors
        );
    }

    /// Contrast with the follow-based timeline, which does carry authors. Same
    /// kind, same limit — the author list is the only difference.
    #[test]
    fn follow_timeline_filter_does_narrow_by_author() {
        let authors: Vec<PublicKey> = (0..3).map(|_| Keys::generate().public_key()).collect();
        let filter = timeline_filter_for_authors(&authors, 20);

        let carried = filter
            .authors
            .expect("the follow timeline filters by author");
        assert_eq!(carried.len(), authors.len());
        for author in &authors {
            assert!(carried.contains(author));
        }
        assert_eq!(filter.kinds, global_timeline_filter(20).kinds);
        assert_eq!(filter.limit, global_timeline_filter(20).limit);
    }

    /// kind:1 only. Other kinds are not part of #10 and must not leak in.
    #[test]
    fn global_timeline_filter_is_text_notes_only() {
        let kinds = global_timeline_filter(20)
            .kinds
            .expect("the global timeline is restricted to one kind");
        assert_eq!(kinds.len(), 1);
        assert!(kinds.contains(&Kind::TextNote));
    }

    #[test]
    fn global_timeline_filter_carries_the_requested_limit() {
        for limit in [1usize, 20, 50, 500] {
            assert_eq!(global_timeline_filter(limit).limit, Some(limit));
        }
    }

    /// kind + limit and nothing else. No since/until/search/ids/tag query: the
    /// goal is "the newest N notes, whoever wrote them", and every extra
    /// dimension is a filter option nobody asked for.
    ///
    /// Compared as the whole serialized filter rather than field by field:
    /// `Filter`'s `Serialize` skips what is unset and flattens the tag queries,
    /// so this is the exact request that goes to the relay. A dimension the SDK
    /// grows later cannot slip through here the way it would past a
    /// hand-written list of `is_none()` checks.
    #[test]
    fn global_timeline_filter_adds_no_other_constraints() {
        assert_eq!(
            serde_json::to_value(global_timeline_filter(20)).unwrap(),
            serde_json::json!({ "kinds": [1], "limit": 20 }),
        );
    }

    /// No window, no change: the existing filters go out exactly as before.
    #[test]
    fn an_empty_window_leaves_the_filter_alone() {
        assert_eq!(
            Window::default().apply(global_timeline_filter(20)),
            global_timeline_filter(20)
        );
    }

    /// `--until` / `--since` become the NIP-01 `until` / `since` of the request.
    #[test]
    fn a_window_adds_until_and_since() {
        let window = Window {
            since: Some(1_700_000_000),
            until: Some(1_700_003_600),
        };
        assert_eq!(
            serde_json::to_value(window.apply(global_timeline_filter(8))).unwrap(),
            serde_json::json!({
                "kinds": [1],
                "limit": 8,
                "since": 1_700_000_000,
                "until": 1_700_003_600,
            }),
        );
    }

    /// One read for the replies of every listed note: kind:1 with `#e` set to them.
    #[test]
    fn replies_are_kind1_notes_tagging_the_target() {
        let id = EventId::from_hex(&"ab".repeat(32)).unwrap();
        assert_eq!(
            serde_json::to_value(replies_filter(&[id], 20)).unwrap(),
            serde_json::json!({ "kinds": [1], "#e": ["ab".repeat(32)], "limit": 20 }),
        );
    }
}
