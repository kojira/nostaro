use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};
use nostr_sdk::prelude::*;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::client;
use crate::config::NostaroConfig;
use crate::keys;
use crate::output;
use crate::read_extras::{self, Extras};
use crate::refs::{self, Reference};

/// The most ancestors `--ancestors` walks (one relay read per step).
pub const MAX_ANCESTORS: usize = 20;

/// What `get` reads besides the events themselves.
#[derive(Debug, Clone, Copy, Default)]
pub struct GetOptions {
    /// Also fetch the reply parent, the thread root and the quoted notes of each event.
    pub with_refs: bool,
    /// Walk the reply-parent chain of the first event up to this many notes.
    pub ancestors: usize,
    /// Also fetch up to this many kind:1 replies to the first event.
    pub replies: usize,
    pub extras: Extras,
}

/// An event id given on the command line, and the relays an nevent hints at.
fn parse_id(input: &str) -> Result<(EventId, Vec<RelayUrl>)> {
    let input = input.trim();
    let bare = input.strip_prefix("nostr:").unwrap_or(input);
    if bare.starts_with("nevent1") {
        let event = Nip19Event::from_bech32(bare)?;
        return Ok((event.event_id, event.relays));
    }
    let id = EventId::parse(bare).map_err(|_| anyhow!("Invalid event id: {}", input))?;
    Ok((id, Vec::new()))
}

pub async fn run(event_ids: &[String], options: GetOptions) -> Result<()> {
    if event_ids.is_empty() {
        bail!("at least one event id is required");
    }
    let mut ids = Vec::new();
    let mut relay_hints = Vec::new();
    for raw in event_ids {
        let (id, hints) = parse_id(raw)?;
        if !ids.contains(&id) {
            ids.push(id);
        }
        relay_hints.extend(hints);
    }

    let config = NostaroConfig::load()?;
    let keys = keys::keys_from_config(&config)?;
    let nostr_client = client::create_client(&keys, &config).await?;
    for relay in &relay_hints {
        let _ = nostr_client.add_relay(relay).await;
    }
    if !relay_hints.is_empty() {
        nostr_client.connect().await;
    }

    let own_pubkey = keys.public_key();
    let (events, petnames) =
        tokio::join!(client::fetch_events_by_ids(&nostr_client, &ids), async {
            if options.extras.names && output::is_json() {
                client::fetch_own_petnames(&nostr_client, &own_pubkey).await
            } else {
                HashMap::new()
            }
        });
    let mut events = events?;
    // The order asked for, not the relay's.
    events.sort_by_key(|e| ids.iter().position(|id| *id == e.id));
    let found: HashSet<EventId> = events.iter().map(|e| e.id).collect();
    let missing: Vec<String> = ids
        .iter()
        .filter(|id| !found.contains(id))
        .map(|id| id.to_hex())
        .collect();

    if !output::is_json() {
        let result = print_text(&nostr_client, &events, &missing).await;
        nostr_client.disconnect().await;
        return result;
    }

    let references: Vec<(String, Reference)> = if options.with_refs {
        events
            .iter()
            .flat_map(|e| refs::references(e).into_iter().map(|r| (e.id.to_hex(), r)))
            .collect()
    } else {
        Vec::new()
    };
    let ref_ids: Vec<EventId> = references
        .iter()
        .filter_map(|(_, r)| EventId::from_hex(&r.id).ok())
        .filter(|id| !found.contains(id))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let mut ref_events = client::fetch_events_by_ids(&nostr_client, &ref_ids).await?;
    ref_events.extend(events.iter().cloned());

    let ancestors = match events.first() {
        Some(first) if options.ancestors > 0 => {
            fetch_ancestors(&nostr_client, first, options.ancestors.min(MAX_ANCESTORS)).await?
        }
        _ => Vec::new(),
    };
    let replies = match events.first() {
        Some(first) => client::fetch_replies(&nostr_client, &[first.id], options.replies).await?,
        None => Vec::new(),
    };

    let ref_entries: Vec<serde_json::Value> = references
        .iter()
        .map(|(of, r)| {
            let event = ref_events.iter().find(|e| e.id.to_hex() == r.id);
            Ok(serde_json::json!({
                "of": of,
                "role": r.role.as_str(),
                "id": r.id,
                "event": event.map(serde_json::to_value).transpose()?,
            }))
        })
        .collect::<Result<_>>()?;
    let mut document = serde_json::json!({
        "count": events.len(),
        "events": events.iter().map(serde_json::to_value).collect::<Result<Vec<_>, _>>()?,
        "missing": missing,
    });
    if options.with_refs {
        document["refs"] = serde_json::Value::Array(ref_entries);
    }
    if options.ancestors > 0 {
        document["ancestors"] = serde_json::to_value(&ancestors)?;
    }
    if options.replies > 0 {
        document["replies"] = serde_json::to_value(&replies)?;
    }
    let mut listed: Vec<&Event> = Vec::new();
    let mut seen = HashSet::new();
    for event in events
        .iter()
        .chain(&ref_events)
        .chain(&ancestors)
        .chain(&replies)
    {
        if seen.insert(event.id) {
            listed.push(event);
        }
    }
    read_extras::add_to(
        &nostr_client,
        &mut document,
        &listed,
        options.extras,
        &petnames,
    )
    .await?;
    output::write_json(&document)?;

    nostr_client.disconnect().await;
    Ok(())
}

/// The reply-parent chain of `event`, nearest last (root-most first), at most `max` notes.
/// One relay read per step; stops at a note that is not a reply or cannot be found.
async fn fetch_ancestors(client: &Client, event: &Event, max: usize) -> Result<Vec<Event>> {
    let mut chain = Vec::new();
    let mut seen = HashSet::from([event.id]);
    let mut current = event.clone();
    while chain.len() < max {
        let Some(parent) = read_extras::reply_parent(&current) else {
            break;
        };
        let Ok(parent_id) = EventId::from_hex(&parent) else {
            break;
        };
        if !seen.insert(parent_id) {
            break;
        }
        let Some(found) = client::fetch_event_by_id(client, &parent_id).await? else {
            break;
        };
        chain.push(found.clone());
        current = found;
    }
    chain.reverse();
    Ok(chain)
}

/// The text listing (unchanged for a single id): details plus the reaction count.
async fn print_text(client: &Client, events: &[Event], missing: &[String]) -> Result<()> {
    if events.is_empty() {
        bail!("Event not found: {}", missing.join(", "));
    }
    for (index, event) in events.iter().enumerate() {
        if index > 0 {
            println!("{}", "-".repeat(60));
        }
        println!("Event ID:    {}", event.id.to_hex());
        println!("Author:      {}", event.pubkey.to_bech32()?);
        let timestamp = event.created_at.as_u64() as i64;
        let datetime = DateTime::<Utc>::from_timestamp(timestamp, 0)
            .map(|dt| dt.format("%Y-%m-%d %H:%M:%S UTC").to_string())
            .unwrap_or_else(|| "unknown".to_string());
        println!("Created at:  {}", datetime);
        println!("Kind:        {}", event.kind.as_u16());
        println!("Content:     {}", event.content);

        let reaction_filter = Filter::new()
            .kind(Kind::Reaction)
            .event(event.id)
            .limit(100);
        let reactions = client
            .fetch_events(reaction_filter, Duration::from_secs(10))
            .await?;
        println!("Reactions:   {}", reactions.into_iter().count());
    }
    for id in missing {
        eprintln!("Not found:   {}", id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_parse_from_hex_note_nevent_and_nostr_uris() {
        let id = EventId::from_hex(&"ab".repeat(32)).unwrap();
        let note = id.to_bech32().unwrap();
        let nevent = Nip19Event::new(id)
            .relays([RelayUrl::parse("wss://relay.example.com").unwrap()])
            .to_bech32()
            .unwrap();
        assert_eq!(parse_id(&"ab".repeat(32)).unwrap().0, id);
        assert_eq!(parse_id(&note).unwrap().0, id);
        assert_eq!(parse_id(&format!("nostr:{note}")).unwrap().0, id);
        let (from_nevent, hints) = parse_id(&format!("nostr:{nevent}")).unwrap();
        assert_eq!(from_nevent, id);
        assert_eq!(hints.len(), 1);
        assert!(parse_id("npub1notanevent").is_err());
    }
}
