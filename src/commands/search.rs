use anyhow::Result;
use chrono::{DateTime, Utc};
use nostr_sdk::prelude::*;
use std::collections::HashMap;

use crate::client::{self, Window};
use crate::config::NostaroConfig;
use crate::keys;
use crate::outln;
use crate::output;
use crate::read_extras::{self, Extras};

/// The user's petnames. Search relays given with `--relay` are not where the user's contact
/// list is kept, so it is then read from the config's relays.
async fn own_petnames(
    keys: &Keys,
    config: &NostaroConfig,
    search_client: &Client,
    searches_config_relays: bool,
) -> HashMap<PublicKey, String> {
    let own = keys.public_key();
    if searches_config_relays {
        return client::fetch_own_petnames(search_client, &own).await;
    }
    let Ok(config_client) = client::create_client(keys, config).await else {
        return HashMap::new();
    };
    let petnames = client::fetch_own_petnames(&config_client, &own).await;
    config_client.disconnect().await;
    petnames
}

/// `relays` (when not empty) replaces the config's relays: NIP-50 is only answered by relays
/// that implement it, which are often not the ones an account posts to.
pub async fn run(
    query: &str,
    limit: usize,
    relays: &[String],
    window: Window,
    extras: Extras,
) -> Result<()> {
    let config = NostaroConfig::load()?;
    let keys = keys::keys_from_config(&config)?;
    let nostr_client = if relays.is_empty() {
        client::create_client(&keys, &config).await?
    } else {
        client::create_client_with_relay_list(&keys, relays).await?
    };

    println!("Searching for \"{}\"...\n", query);

    let (events, petnames) = tokio::join!(
        client::search_notes(&nostr_client, query, limit, window),
        async {
            if extras.names && output::is_json() {
                own_petnames(&keys, &config, &nostr_client, relays.is_empty()).await
            } else {
                HashMap::new()
            }
        }
    );
    let events = events?;

    // No match is still a result: --out gets an empty listing rather than no
    // file at all, so the body is emitted in every case.
    if events.is_empty() {
        println!("No notes found matching \"{}\".", query);
    }

    if output::is_json() {
        let notes: Result<Vec<serde_json::Value>> = events
            .iter()
            .map(|event| Ok(serde_json::to_value(event)?))
            .collect();
        let mut document = serde_json::json!({
            "count": events.len(),
            "events": notes?,
        });
        let listed: Vec<&Event> = events.iter().collect();
        read_extras::add_to(&nostr_client, &mut document, &listed, extras, &petnames).await?;
        output::write_json(&document)?;
    } else {
        output::open_body()?;
        for event in &events {
            let npub = event.pubkey.to_bech32()?;
            let short_npub = &npub;
            let timestamp = event.created_at.as_u64() as i64;
            let datetime = DateTime::<Utc>::from_timestamp(timestamp, 0)
                .map(|dt| dt.format("%Y-%m-%d %H:%M:%S UTC").to_string())
                .unwrap_or_else(|| "unknown".to_string());

            outln!("[{}] {}", short_npub, datetime)?;
            outln!("{}", event.content)?;
            let note_id = event.id.to_bech32()?;
            outln!("  id: {}", note_id)?;
            outln!("{}", "-".repeat(60))?;
        }
    }

    if !events.is_empty() {
        println!("\nFound {} note(s).", events.len());
    }

    nostr_client.disconnect().await;
    Ok(())
}
