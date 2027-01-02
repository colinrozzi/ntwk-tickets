//! Peers an app is to catch up with, each in a way of its own: what's between the two is slow or stops, or the other
//! has yet to read its store. And stores to start one with.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use ed25519_dalek::{Signer, SigningKey};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A node's store, as it's written by someone who isn't here: each event, with its line in the log
pub struct Store {
    who: SigningKey,
    events: Vec<(String, Vec<u8>, String)>,
}

impl Store {
    pub fn new() -> Store {
        Store { who: SigningKey::from_bytes(&[7; 32]), events: Vec::new() }
    }

    /// Answers its id, as the node names it
    pub fn event(&mut self, ntwk: Option<&str>, parents: &[String], body: &str) -> String {
        let key = format!("ed25519:{}", hex(self.who.verifying_key().as_bytes()));
        let text = ntwk_event::encode(ntwk, &key, parents, body.as_bytes()).unwrap();
        let id = ntwk_event::id_of(&text);
        let file = [self.who.sign(ntwk_event::to_sign(&id).as_bytes()).to_bytes().as_slice(), &text].concat();
        self.events.push((id.clone(), file, format!("{id} {} {key} {}\n", ntwk.unwrap_or("-"), parents.first().map_or("-", |p| p))));
        id
    }

    /// Put the first `n` of them in a home that has none yet
    pub fn put(&self, home: &Path, n: usize) {
        let node = home.join("node");
        std::fs::create_dir_all(node.join("events")).unwrap();
        for (id, file, _) in &self.events[..n] {
            std::fs::write(node.join("events").join(id), file).unwrap();
        }
        std::fs::write(node.join("log"), self.events[..n].iter().map(|e| e.2.as_str()).collect::<String>()).unwrap();
    }

    /// The first `n` of these, and then all of the others
    pub fn then(mut self, n: usize, others: Store) -> Store {
        self.events.truncate(n);
        self.events.extend(others.events);
        self
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }
}

/// What's between an app and the one at the address it's for
#[derive(Clone, Copy, Default)]
pub struct Between {
    /// how long everything takes, each way
    pub takes: Duration,
    /// once this many bytes have come from the other, the rest waits so long
    pub holds: Option<(usize, Duration)>,
    /// how many bytes a second get to the other, if it's slow to take them
    pub gets: Option<u32>,
}

/// Where to connect instead of `to`, for what's between to be so
pub async fn between(to: &str, how: Between) -> String {
    let (listener, to) = (TcpListener::bind("127.0.0.1:0").await.unwrap(), to.to_string());
    let at = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((near, _)) = listener.accept().await {
            let Ok(far) = TcpStream::connect(&to).await else { continue };
            let ((near_in, near_out), (far_in, far_out)) = (near.into_split(), far.into_split());
            tokio::spawn(carry(near_in, far_out, Between { holds: None, ..how }));
            tokio::spawn(carry(far_in, near_out, Between { gets: None, ..how }));
        }
    });
    at
}

async fn carry(mut from: impl AsyncReadExt + Unpin + Send + 'static, mut to: impl AsyncWriteExt + Unpin, how: Between) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(tokio::time::Instant, Vec<u8>)>();
    tokio::spawn(async move {
        let mut buf = vec![0; 16 << 10];
        while let Ok(n) = from.read(&mut buf).await {
            if n == 0 || tx.send((tokio::time::Instant::now() + how.takes, buf[..n].to_vec())).is_err() {
                break;
            }
        }
    });
    let (mut gone, mut holds) = (0, how.holds);
    while let Some((due, bytes)) = rx.recv().await {
        tokio::time::sleep_until(due).await;
        let mut rest = &bytes[..];
        if let Some((after, long)) = holds.filter(|(after, _)| gone + bytes.len() > *after) {
            let (now, later) = bytes.split_at(after - gone);
            if to.write_all(now).await.is_err() {
                return;
            }
            tokio::time::sleep(long).await;
            (holds, rest) = (None, later);
        }
        gone += bytes.len();
        if let Some(gets) = how.gets {
            tokio::time::sleep(Duration::from_secs_f64(bytes.len() as f64 / gets as f64)).await;
        }
        if to.write_all(rest).await.is_err() {
            return;
        }
    }
}

/// Another node of mine, which has yet to read its store: till then it holds nothing of what it syncs
struct Late {
    key: SigningKey,
    scope: String,
    nonces: u64,
    files: BTreeMap<String, Vec<u8>>,
}

impl ntwk_sync::App for Late {
    fn key(&self) -> String {
        hex(self.key.verifying_key().as_bytes())
    }
    fn sign(&mut self, data: &[u8]) -> Result<[u8; 64], String> {
        Ok(self.key.sign(data).to_bytes())
    }
    fn nonce(&mut self) -> String {
        self.nonces += 1;
        format!("{:032x}", self.nonces)
    }
    fn knows(&self, key: &str) -> bool {
        key == self.key()
    }
    fn offer(&self, _key: &str) -> Vec<String> {
        vec![self.scope.clone()]
    }
    fn take_up(&mut self, _key: &str, _scope: &str) -> bool {
        false
    }
    fn ids(&self, _scope: &str, prefix: &str) -> Vec<String> {
        self.files.keys().filter(|id| id.starts_with(prefix)).cloned().collect()
    }
    fn scopes_of(&self, _text: &[u8]) -> Vec<String> {
        vec![self.scope.clone()]
    }
    fn get(&mut self, ids: &[String]) -> Vec<(String, Vec<u8>)> {
        ids.iter().filter_map(|id| Some((id.clone(), self.files.get(id)?.clone()))).collect()
    }
    fn admit(&mut self, _file: &[u8]) -> Result<String, String> {
        Err("its store has it already".to_string())
    }
}

/// Be a node of the person whose keys these are, that syncs this project (its bare id). Once someone has connected, it
/// takes `reads` to read what the node in `home` has of it, all at once. Answers where it is
pub async fn reads_late(keys: &Path, scope: &str, home: &Path, reads: Duration) -> String {
    let seed = std::fs::read_to_string(keys.join("ntwk-me.key")).unwrap();
    let seed: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&seed.trim()[2 * i..2 * i + 2], 16).unwrap()).collect();
    let mut node = Late { key: SigningKey::from_bytes(&seed.try_into().unwrap()), scope: scope.to_string(), nonces: 0, files: BTreeMap::new() };
    let named = format!("sha256:{scope}");
    let log = std::fs::read_to_string(home.join("node/log")).unwrap();
    let ids: BTreeSet<&str> = log.lines().filter_map(|l| l.split(' ').next().filter(|id| *id == named || l.split(' ').nth(1) == Some(&named))).collect();
    let files: BTreeMap<String, Vec<u8>> = ids.into_iter().map(|id| (id.trim_start_matches("sha256:").to_string(), std::fs::read(home.join("node/events").join(id)).unwrap())).collect();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        let (mut conn, _) = listener.accept().await.unwrap();
        let mut sync = ntwk_sync::Sync::new();
        let mut out = sync.open(&mut node, "app", false);
        let read = tokio::time::sleep(reads);
        tokio::pin!(read);
        let mut buf = vec![0; 64 << 10];
        loop {
            assert!(out.close.is_empty(), "{:?}", out.close);
            for (_, bytes) in out.send {
                if conn.write_all(&bytes).await.is_err() {
                    return;
                }
            }
            out = tokio::select! {
                n = conn.read(&mut buf) => match n {
                    Ok(n) if n > 0 => sync.receive(&mut node, "app", &buf[..n]),
                    _ => return,
                },
                _ = &mut read, if node.files.is_empty() => {
                    node.files = files.clone();
                    let all: Vec<_> = node.files.keys().map(|id| (id.clone(), vec![node.scope.clone()])).collect();
                    sync.stored(&mut node, &all)
                }
            };
        }
    });
    at
}
