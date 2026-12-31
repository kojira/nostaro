//! A relay on localhost, just enough of NIP-01 for the tests: it stores events, answers `REQ`
//! and can be told to misbehave. Nothing here leaves the machine.

use std::sync::{Arc, Mutex, MutexGuard};

use base64::Engine;
use nostr_sdk::hashes::{sha1, Hash};
use nostr_sdk::prelude::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const TEXT: u8 = 0x1;
const CLOSE: u8 = 0x8;
const PING: u8 = 0x9;
const PONG: u8 = 0xA;

/// How the relay treats a `REQ`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reads {
    /// The stored events, then EOSE.
    Answer,
    /// `CLOSED` with an error.
    Refuse,
    /// Nothing at all.
    Ignore,
}

struct State {
    reads: Reads,
    stored: Vec<Event>,
    published: Vec<Event>,
    requests: Vec<Filter>,
}

#[derive(Clone)]
pub struct FakeRelay {
    pub url: String,
    state: Arc<Mutex<State>>,
}

impl FakeRelay {
    pub async fn start(reads: Reads, stored: Vec<Event>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay = Self {
            url: format!("ws://{}", listener.local_addr().unwrap()),
            state: Arc::new(Mutex::new(State {
                reads,
                stored,
                published: Vec::new(),
                requests: Vec::new(),
            })),
        };
        let accepting = relay.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let relay = accepting.clone();
                tokio::spawn(async move { relay.serve(stream).await });
            }
        });
        relay
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn store(&self, event: Event) {
        self.state().stored.push(event);
    }

    pub fn set_reads(&self, reads: Reads) {
        self.state().reads = reads;
    }

    /// How many `REQ`s asked for this kind.
    pub fn requests_for(&self, kind: Kind) -> usize {
        self.state()
            .requests
            .iter()
            .filter(|f| f.kinds.as_ref().is_some_and(|kinds| kinds.contains(&kind)))
            .count()
    }

    /// The events clients sent, in order.
    pub fn published(&self) -> Vec<Event> {
        self.state().published.clone()
    }

    /// Ends with the connection; an error is the client hanging up.
    async fn serve(&self, stream: TcpStream) -> Option<()> {
        let mut stream = BufReader::new(stream);
        handshake(&mut stream).await?;
        loop {
            let (opcode, payload) = read_frame(&mut stream).await?;
            match opcode {
                TEXT => {
                    for reply in self.answer(&payload) {
                        write_frame(&mut stream, TEXT, reply.to_string().as_bytes()).await?;
                    }
                }
                PING => write_frame(&mut stream, PONG, &payload).await?,
                CLOSE => return None,
                _ => {}
            }
        }
    }

    fn answer(&self, message: &[u8]) -> Vec<serde_json::Value> {
        let message: serde_json::Value = serde_json::from_slice(message).unwrap();
        let mut state = self.state();
        match message[0].as_str() {
            Some("REQ") => {
                let id = &message[1];
                let filter: Filter = serde_json::from_value(message[2].clone()).unwrap();
                state.requests.push(filter.clone());
                match state.reads {
                    Reads::Ignore => Vec::new(),
                    Reads::Refuse => {
                        vec![serde_json::json!(["CLOSED", id, "error: try again later"])]
                    }
                    Reads::Answer => {
                        let mut found: Vec<&Event> = state
                            .stored
                            .iter()
                            .filter(|event| filter.match_event(event))
                            .collect();
                        found.sort_by_key(|event| std::cmp::Reverse(event.created_at));
                        found.truncate(filter.limit.unwrap_or(usize::MAX));
                        found
                            .into_iter()
                            .map(|event| serde_json::json!(["EVENT", id, event]))
                            .chain([serde_json::json!(["EOSE", id])])
                            .collect()
                    }
                }
            }
            Some("EVENT") => {
                let event: Event = serde_json::from_value(message[1].clone()).unwrap();
                let ok = serde_json::json!(["OK", event.id, true, ""]);
                state.stored.push(event.clone());
                state.published.push(event);
                vec![ok]
            }
            _ => Vec::new(),
        }
    }
}

/// RFC 6455 opening handshake.
async fn handshake(stream: &mut BufReader<TcpStream>) -> Option<()> {
    let mut key = String::new();
    loop {
        let mut line = String::new();
        stream.read_line(&mut line).await.ok()?;
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("sec-websocket-key") {
                key = value.trim().to_string();
            }
        }
    }
    let digest = sha1::Hash::hash(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    let accept = base64::engine::general_purpose::STANDARD.encode(digest.to_byte_array());
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(response.as_bytes()).await.ok()
}

/// One client frame (always masked; the client does not split messages).
async fn read_frame(stream: &mut BufReader<TcpStream>) -> Option<(u8, Vec<u8>)> {
    let opcode = stream.read_u8().await.ok()? & 0x0F;
    let len = match stream.read_u8().await.ok()? & 0x7F {
        126 => stream.read_u16().await.ok()? as usize,
        127 => stream.read_u64().await.ok()? as usize,
        len => len as usize,
    };
    let mut mask = [0u8; 4];
    stream.read_exact(&mut mask).await.ok()?;
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).await.ok()?;
    for (byte, key) in payload.iter_mut().zip(mask.iter().cycle()) {
        *byte ^= key;
    }
    Some((opcode, payload))
}

async fn write_frame(stream: &mut BufReader<TcpStream>, opcode: u8, payload: &[u8]) -> Option<()> {
    let mut frame = vec![0x80 | opcode];
    match payload.len() {
        len @ 0..=125 => frame.push(len as u8),
        len @ 126..=0xFFFF => {
            frame.push(126);
            frame.extend((len as u16).to_be_bytes());
        }
        len => {
            frame.push(127);
            frame.extend((len as u64).to_be_bytes());
        }
    }
    frame.extend(payload);
    stream.write_all(&frame).await.ok()
}
