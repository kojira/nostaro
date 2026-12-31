//! A read that says which relays answered it.
//!
//! `Client::fetch_events` returns `Ok` with no events both when the relays have nothing and
//! when they never answered (timeout, refused connection, `CLOSED`). Where the difference
//! matters — a contact list that is about to be replaced — each relay is asked here on its
//! own, and only an EOSE counts as an answer.

use std::time::Duration;

use nostr_sdk::prelude::*;
use tokio::task::JoinSet;

/// What one relay said to a request.
#[derive(Debug, Clone)]
pub struct RelayAnswer {
    pub relay: RelayUrl,
    /// The matching events it sent, even if it did not finish.
    pub events: Vec<Event>,
    /// Why the stored events were not read to the end; `None` when they were (EOSE).
    pub failure: Option<String>,
}

/// Send `filter` to every read relay of `client` and wait up to `timeout` for all of them.
pub async fn ask_every_relay(
    client: &Client,
    filter: &Filter,
    timeout: Duration,
) -> Vec<RelayAnswer> {
    let mut requests = JoinSet::new();
    for (url, relay) in client.relays().await {
        if relay.flags().has_read() {
            requests.spawn(ask(url, relay, filter.clone(), timeout));
        }
    }
    requests.join_all().await
}

async fn ask(url: RelayUrl, relay: Relay, filter: Filter, timeout: Duration) -> RelayAnswer {
    let mut events = Vec::new();
    let read = read_to_eose(&relay, &filter, timeout, &mut events);
    let failure = match tokio::time::timeout(timeout, read).await {
        Ok(Ok(())) => None,
        Ok(Err(reason)) => Some(reason),
        Err(_) => Some("no answer in time".to_string()),
    };
    RelayAnswer {
        relay: url,
        events,
        failure,
    }
}

async fn read_to_eose(
    relay: &Relay,
    filter: &Filter,
    timeout: Duration,
    events: &mut Vec<Event>,
) -> Result<(), String> {
    let id = SubscriptionId::generate();
    // Listening starts before the request goes out, so the answer cannot be missed.
    let mut notifications = relay.notifications();
    // The SDK closes the subscription, and repeats the request after a NIP-42 login.
    let auto_close = SubscribeAutoCloseOptions::default().timeout(Some(timeout));
    relay
        .subscribe_with_id(
            id.clone(),
            filter.clone(),
            SubscribeOptions::default().close_on(Some(auto_close)),
        )
        .await
        .map_err(|e| e.to_string())?;

    loop {
        match notifications.recv().await.map_err(|e| e.to_string())? {
            RelayNotification::Message { message } => match message {
                RelayMessage::Event {
                    subscription_id,
                    event,
                } if *subscription_id == id => {
                    if filter.match_event(&event) {
                        events.push(event.into_owned());
                    }
                }
                RelayMessage::EndOfStoredEvents(subscription_id) if *subscription_id == id => {
                    return Ok(())
                }
                RelayMessage::Closed {
                    subscription_id,
                    message,
                } if *subscription_id == id
                    && MachineReadablePrefix::parse(&message)
                        != Some(MachineReadablePrefix::AuthRequired) =>
                {
                    return Err(format!("closed the request: {message}"));
                }
                _ => {}
            },
            RelayNotification::AuthenticationFailed => {
                return Err("authentication failed".to_string())
            }
            RelayNotification::Shutdown => return Err("disconnected".to_string()),
            _ => {}
        }
    }
}

/// The current version of a replaceable event: the newest `created_at`, and the smallest id
/// when they tie (NIP-01).
pub fn current_version(answers: &[RelayAnswer]) -> Option<&Event> {
    answers
        .iter()
        .flat_map(|answer| &answer.events)
        .min_by_key(|event| (std::cmp::Reverse(event.created_at), event.id))
}

/// The relays that did not answer, as `url: reason`.
pub fn failures(answers: &[RelayAnswer]) -> Vec<String> {
    answers
        .iter()
        .filter_map(|answer| Some(format!("{}: {}", answer.relay, answer.failure.as_ref()?)))
        .collect()
}
