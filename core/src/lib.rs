//! The tickets core's entry: see core.pact. It holds no projects or tickets of its own (tickets-rules
//! does); it owns the connections and the order things happen in:
//!
//! - a watch notification goes to the rules; if who syncs what changed (a project arrived, or its
//!   members changed) the protocol refreshes; the new events are pushed; and a connection that has
//!   a project it shouldn't any more is closed (its peer may connect again, for what's left).
//! - bytes from a peer go to the protocol, and what it answers goes back out.
//!
//! The protocol calls into the rules (ntwk:sync/app) while it runs: nothing here holds state
//! across a call into another package.

#![no_std]

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use packr_guest::{export, import, pack_types, Value, ValueType};
use theater_guest::StateCell;

packr_guest::setup_guest!();

pack_types!(file = "core.pact");

#[import(module = "theater:simple/self", name = "log")]
fn log(msg: String);
#[import(module = "theater:simple/self", name = "self")]
fn self_id() -> String;

#[import(module = "theater:simple/tcp", name = "connect")]
fn tcp_connect(address: String) -> Result<String, String>;
#[import(module = "theater:simple/tcp", name = "listen")]
fn tcp_listen(address: String) -> Result<String, String>;
#[import(module = "theater:simple/tcp", name = "activate")]
fn tcp_activate(conn: String) -> Result<(), String>;
#[import(module = "theater:simple/tcp", name = "set-active")]
fn tcp_set_active(conn: String, mode: String) -> Result<(), String>;
#[import(module = "theater:simple/tcp", name = "send")]
fn tcp_send(conn: String, data: Vec<u8>) -> Result<u64, String>;
#[import(module = "theater:simple/tcp", name = "close")]
fn tcp_close(conn: String) -> Result<(), String>;

#[import(module = "theater:simple/message-server-host", name = "register")]
fn register() -> Result<(), String>;
#[import(module = "ntwk:tickets/rules", name = "setup")]
fn rules_setup(node: String, watcher: String) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "me")]
fn rules_me() -> String;
#[import(module = "ntwk:tickets/rules", name = "as-coordinator")]
fn rules_as_coordinator() -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "writer")]
fn rules_writer() -> String;
#[import(module = "ntwk:tickets/rules", name = "projects")]
fn rules_projects() -> Value;
#[import(module = "ntwk:tickets/rules", name = "tickets")]
fn rules_tickets() -> Value;
#[import(module = "ntwk:tickets/rules", name = "changes")]
fn rules_changes(ticket: String) -> Value;
#[import(module = "ntwk:tickets/rules", name = "start")]
fn rules_start(name: String, members: Vec<String>) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "add")]
fn rules_add(project: String, key: String) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "remove")]
fn rules_remove(project: String, key: String) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "manager")]
fn rules_manager(project: String, key: String) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "open")]
fn rules_open(project: String, title: String, body: String, parent: String, as_runner: bool) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "status")]
fn rules_status(ticket: String, status: String) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "assign")]
fn rules_assign(ticket: String, key: String) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "comment")]
fn rules_comment(ticket: String, text: String, as_runner: bool) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "link")]
fn rules_link(ticket: String, to: String, as_runner: bool) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "join")]
fn rules_join(project: String, via: String) -> Result<(), String>;
#[import(module = "ntwk:tickets/rules", name = "held")]
fn rules_held(id: String) -> bool;
#[import(module = "ntwk:tickets/rules", name = "shared")]
fn rules_shared(key: String) -> Vec<String>;
#[import(module = "ntwk:tickets/rules", name = "noted")]
fn rules_noted(message: Vec<u8>) -> Value;

#[import(module = "ntwk:sync/protocol", name = "open")]
fn sync_open(conn: String, initiator: bool) -> Value;
#[import(module = "ntwk:sync/protocol", name = "closed")]
fn sync_closed(conn: String) -> bool;
#[import(module = "ntwk:sync/protocol", name = "receive")]
fn sync_receive(conn: String, data: Vec<u8>) -> Value;
#[import(module = "ntwk:sync/protocol", name = "stored")]
fn sync_stored(events: Value) -> Value;
#[import(module = "ntwk:sync/protocol", name = "refresh")]
fn sync_refresh() -> Value;
#[import(module = "ntwk:sync/protocol", name = "peers")]
fn sync_peers() -> Value;

struct Peer {
    address: String,
    conn: Option<String>,
}

struct State {
    peers: Vec<Peer>,
}

static STATE: StateCell<State> = StateCell::new();

// ── values ──────────────────────────────────────────────────────────────────

fn field<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    match v {
        Value::Record { fields, .. } => fields.iter().find(|(n, _)| n == name).map(|(_, v)| v),
        _ => None,
    }
}

fn items(v: Option<&Value>) -> &[Value] {
    match v {
        Some(Value::List { items, .. }) => items,
        _ => &[],
    }
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(x)) => x.clone(),
        _ => String::new(),
    }
}

fn answer(r: Result<Value, String>, ok_type: ValueType) -> Value {
    match r {
        Ok(v) => Value::Result { ok_type, err_type: ValueType::String, value: Ok(Box::new(v)) },
        Err(e) => Value::Result { ok_type, err_type: ValueType::String, value: Err(Box::new(Value::String(e))) },
    }
}

fn string(r: Result<String, String>) -> Value {
    answer(r.map(Value::String), ValueType::String)
}

fn unit(r: Result<(), String>) -> Value {
    if let Err(ref e) = r {
        log(format!("tickets-core: {}", e));
    }
    answer(r.map(|_| Value::Tuple(vec![])), ValueType::Tuple(vec![]))
}

fn listed(v: Value, t: &str) -> Value {
    answer(Ok(v), ValueType::List(Box::new(ValueType::Record(t.to_string()))))
}

fn ready() -> Result<(), String> {
    if STATE.is_set() {
        Ok(())
    } else {
        Err("tickets core: not set up".to_string())
    }
}

// ── the protocol, on TCP ────────────────────────────────────────────────────

fn act(out: Value) {
    for send in items(field(&out, "send")) {
        let conn = text(field(send, "conn"));
        let data: Vec<u8> = items(field(send, "data")).iter().filter_map(|x| if let Value::U8(b) = x { Some(*b) } else { None }).collect();
        if let Err(e) = tcp_send(conn.clone(), data) {
            log(format!("tickets-core: send on {}: {}", conn, e));
        }
    }
    for close in items(field(&out, "close")) {
        let conn = text(field(close, "conn"));
        log(format!("tickets-core: dropping {}: {}", conn, text(field(close, "why"))));
        let _ = tcp_close(conn.clone());
        sync_closed(conn.clone());
        forget(&conn);
    }
}

fn forget(conn: &str) {
    STATE.with_mut(|st| {
        for p in st.peers.iter_mut() {
            if p.conn.as_deref() == Some(conn) {
                p.conn = None;
            }
        }
    });
}

fn connect_all() {
    let todo: Vec<String> = STATE.with(|st| st.peers.iter().filter(|p| p.conn.is_none()).map(|p| p.address.clone()).collect());
    for address in todo {
        // not up: the next tick tries again
        let Ok(conn) = tcp_connect(address.clone()) else { continue };
        STATE.with_mut(|st| {
            if let Some(p) = st.peers.iter_mut().find(|p| p.address == address) {
                p.conn = Some(conn.clone());
            }
        });
        act(sync_open(conn.clone(), true));
        if let Err(e) = tcp_set_active(conn.clone(), "active".to_string()) {
            log(format!("tickets-core: {}: {}", address, e));
            sync_closed(conn.clone());
            forget(&conn);
        }
    }
}

// ── ntwk:tickets/core ──────────────────────────────────────────────────────────

#[export(name = "theater:simple/actor.init")]
fn init(_config: Value) -> Value {
    unit(Ok(()))
}

#[export(name = "ntwk:tickets/core.me")]
fn me() -> Value {
    string(ready().map(|_| rules_me()))
}

#[export(name = "ntwk:tickets/core.writer")]
fn writer() -> Value {
    string(ready().map(|_| rules_writer()))
}

#[export(name = "ntwk:tickets/core.projects")]
fn projects() -> Value {
    match ready() {
        Ok(()) => listed(rules_projects(), "project"),
        Err(e) => listed_err(e, "project"),
    }
}

fn listed_err(e: String, t: &str) -> Value {
    answer(Err(e), ValueType::List(Box::new(ValueType::Record(t.to_string()))))
}

#[export(name = "ntwk:tickets/core.tickets")]
fn tickets() -> Value {
    match ready() {
        Ok(()) => listed(rules_tickets(), "ticket"),
        Err(e) => listed_err(e, "ticket"),
    }
}

#[export(name = "ntwk:tickets/core.changes")]
fn changes(ticket: String) -> Value {
    match ready() {
        Ok(()) => rules_changes(ticket),
        Err(e) => listed_err(e, "change"),
    }
}

#[export(name = "ntwk:tickets/core.start")]
fn start(name: String, members: Vec<String>) -> Value {
    string(ready().and_then(|_| rules_start(name, members)))
}

#[export(name = "ntwk:tickets/core.add")]
fn add(project: String, key: String) -> Value {
    string(ready().and_then(|_| rules_add(project, key)))
}

#[export(name = "ntwk:tickets/core.remove")]
fn remove(project: String, key: String) -> Value {
    string(ready().and_then(|_| rules_remove(project, key)))
}

#[export(name = "ntwk:tickets/core.manager")]
fn manager(project: String, key: String) -> Value {
    string(ready().and_then(|_| rules_manager(project, key)))
}

#[export(name = "ntwk:tickets/core.open")]
fn open(project: String, title: String, body: String, parent: String, as_runner: bool) -> Value {
    string(ready().and_then(|_| rules_open(project, title, body, parent, as_runner)))
}

#[export(name = "ntwk:tickets/core.status")]
fn status(ticket: String, status: String) -> Value {
    string(ready().and_then(|_| rules_status(ticket, status)))
}

#[export(name = "ntwk:tickets/core.assign")]
fn assign(ticket: String, key: String) -> Value {
    string(ready().and_then(|_| rules_assign(ticket, key)))
}

#[export(name = "ntwk:tickets/core.comment")]
fn comment(ticket: String, text: String, as_runner: bool) -> Value {
    string(ready().and_then(|_| rules_comment(ticket, text, as_runner)))
}

#[export(name = "ntwk:tickets/core.link")]
fn link(ticket: String, to: String, as_runner: bool) -> Value {
    string(ready().and_then(|_| rules_link(ticket, to, as_runner)))
}

#[export(name = "ntwk:tickets/core.join")]
fn join(project: String, via: String) -> Value {
    let r = ready().and_then(|_| rules_join(project, via));
    if r.is_ok() {
        // a project to sync with that key now: offer it, and reach any peer not yet connected
        act(sync_refresh());
        connect_all();
    }
    unit(r)
}

/// Whether a peer holds an event of a project (one with this key, or any if it's ""). The protocol
/// has no word for it, but it can be asked: a peer told of a range that differs from its own answers
/// with the ids it has there. So each is told that under the event's whole id there's nothing. One
/// that hasn't got it agrees, and says nothing; one that has it says so, for the rules to note. Ask
/// again until it's true
#[export(name = "ntwk:tickets/core.reached")]
fn reached(project: String, id: String, key: String) -> Value {
    let r = ready().map(|_| {
        if rules_held(id.clone()) {
            return true;
        }
        let ask = format!("range {} {} {} 0", project, id, "0".repeat(64));
        for p in items(Some(&sync_peers())) {
            let theirs = match field(p, "key") {
                Some(Value::Option { value: Some(k), .. }) => text(Some(k)),
                _ => continue,
            };
            let active = items(field(p, "scopes")).iter().any(|sc| text(Some(sc)) == project);
            if active && (key.is_empty() || key == theirs) {
                let _ = tcp_send(text(field(p, "conn")), format!("{}\n{}", ask.len(), ask).into_bytes());
            }
        }
        false
    });
    answer(r.map(Value::Bool), ValueType::Bool)
}

// ── ntwk:tickets/peers ─────────────────────────────────────────────────────────

#[export(name = "ntwk:tickets/peers.setup")]
fn setup(node: String, listen: String) -> Value {
    string((|| {
        STATE.set(State { peers: Vec::new() });
        register()?;
        let me = rules_setup(node, self_id())?;
        tcp_listen(listen.clone()).map_err(|e| format!("listening on {}: {}", listen, e))?;
        log(format!("tickets-core: {} syncing on {}", &me[..8], listen));
        Ok(me)
    })())
}

#[export(name = "ntwk:tickets/peers.as-coordinator")]
fn as_coordinator() -> Value {
    string(ready().and_then(|_| rules_as_coordinator()))
}

#[export(name = "ntwk:tickets/peers.add-peer")]
fn add_peer(address: String) -> Value {
    let new = ready().is_ok()
        && STATE.with_mut(|st| {
            if st.peers.iter().any(|p| p.address == address) {
                return false;
            }
            st.peers.push(Peer { address, conn: None });
            true
        });
    if new {
        connect_all();
    }
    unit(Ok(()))
}

#[export(name = "ntwk:tickets/peers.tick")]
fn tick() -> Value {
    if ready().is_ok() {
        connect_all();
    }
    unit(Ok(()))
}

#[export(name = "ntwk:tickets/peers.connected")]
fn connected() -> Value {
    let peers = match ready() {
        Ok(()) => sync_peers(),
        Err(e) => return listed_err(e, "connected"),
    };
    let all = items(Some(&peers))
        .iter()
        .map(|p| Value::Record {
            type_name: "connected".to_string(),
            fields: vec![
                (
                    "key".to_string(),
                    Value::String(match field(p, "key") {
                        Some(Value::Option { value: Some(k), .. }) => text(Some(k)),
                        _ => String::new(),
                    }),
                ),
                ("projects".to_string(), Value::List { elem_type: ValueType::String, items: items(field(p, "scopes")).to_vec() }),
            ],
        })
        .collect();
    listed(Value::List { elem_type: ValueType::Record("connected".to_string()), items: all }, "connected")
}

#[export(name = "ntwk:tickets/peers.status")]
fn peers_status() -> Value {
    string(ready().map(|_| {
        let mut out = format!("key {}\n", rules_me());
        for p in items(Some(&rules_projects())) {
            out.push_str(&format!(
                "project {} {} ({} tickets, {} members{})\n",
                &text(field(p, "id"))[..16],
                text(field(p, "name")),
                match field(p, "tickets") {
                    Some(Value::U32(n)) => *n,
                    _ => 0,
                },
                items(field(p, "members")).len(),
                if matches!(field(p, "here"), Some(Value::Bool(true))) { "" } else { ", joining" }
            ));
        }
        for p in items(Some(&sync_peers())) {
            let who = match field(p, "key") {
                Some(Value::Option { value: Some(k), .. }) => text(Some(k))[..8].to_string(),
                _ => "connecting".to_string(),
            };
            let dir = if matches!(field(p, "initiator"), Some(Value::Bool(true))) { "to" } else { "from" };
            out.push_str(&format!("peer {} {} syncing {} projects\n", dir, who, items(field(p, "scopes")).len()));
        }
        out
    }))
}

// ── Theater's callbacks ─────────────────────────────────────────────────────

#[export(name = "theater:simple/tcp-client.handle-connection")]
fn handle_connection(conn: String) -> Value {
    if let Err(e) = tcp_activate(conn.clone()) {
        return unit(Err(e));
    }
    act(sync_open(conn.clone(), false));
    unit(tcp_set_active(conn, "active".to_string()))
}

#[export(name = "theater:simple/tcp-client.handle-connection-transfer")]
fn handle_connection_transfer(conn: String) -> Value {
    let _ = tcp_close(conn);
    unit(Ok(()))
}

#[export(name = "theater:simple/tcp-client.on-data")]
fn on_data(conn: String, data: Vec<u8>) -> Value {
    act(sync_receive(conn, data));
    unit(Ok(()))
}

#[export(name = "theater:simple/tcp-client.on-close")]
fn on_close(conn: String, _reason: String) -> Value {
    sync_closed(conn.clone());
    forget(&conn);
    unit(Ok(()))
}

/// The node's watch: the rules place what arrived, then it's synced
#[export(name = "theater:simple/message-server-client.handle-send")]
fn handle_send(message: Vec<u8>) -> Value {
    if ready().is_err() {
        return unit(Ok(()));
    }
    let noted = rules_noted(message);
    let policy = matches!(field(&noted, "policy"), Some(Value::Bool(true)));
    if policy {
        act(sync_refresh());
    }
    if let Some(events) = field(&noted, "events") {
        if !items(Some(events)).is_empty() {
            act(sync_stored(events.clone()));
        }
    }
    if policy {
        // after the push: someone removed hears that they were
        drop_stale();
    }
    unit(Ok(()))
}

/// Close the connections that have a project they shouldn't any more: the protocol can't take one
/// back
fn drop_stale() {
    for p in items(Some(&sync_peers())) {
        let Some(Value::Option { value: Some(key), .. }) = field(p, "key") else { continue };
        let shared = rules_shared(text(Some(key)));
        if items(field(p, "scopes")).iter().any(|sc| !shared.contains(&text(Some(sc)))) {
            let conn = text(field(p, "conn"));
            log(format!("tickets-core: dropping {}: no longer a member of a project", conn));
            let _ = tcp_close(conn.clone());
            sync_closed(conn.clone());
            forget(&conn);
        }
    }
}

#[export(name = "theater:simple/message-server-client.handle-request")]
fn handle_request(_id: String, _message: Vec<u8>) -> Value {
    answer(Ok(Value::Option { inner_type: ValueType::List(Box::new(ValueType::U8)), value: None }), ValueType::Option(Box::new(ValueType::List(Box::new(ValueType::U8)))))
}

#[export(name = "theater:simple/message-server-client.handle-channel-open")]
fn handle_channel_open(_id: String, _message: Vec<u8>) -> Value {
    let refuse = Value::Record {
        type_name: "channel-accept".to_string(),
        fields: vec![
            ("accepted".to_string(), Value::Bool(false)),
            ("message".to_string(), Value::Option { inner_type: ValueType::List(Box::new(ValueType::U8)), value: None }),
        ],
    };
    answer(Ok(refuse), ValueType::Record("channel-accept".to_string()))
}

#[export(name = "theater:simple/message-server-client.handle-channel-message")]
fn handle_channel_message(_id: String, _message: Vec<u8>) -> Value {
    unit(Ok(()))
}

#[export(name = "theater:simple/message-server-client.handle-channel-close")]
fn handle_channel_close(_id: String) -> Value {
    unit(Ok(()))
}
