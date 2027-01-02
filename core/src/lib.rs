//! The tickets core's entry: see core.pact. It holds no projects or tickets of its own (tickets-rules
//! does), nor connections (ntwk-peers does); it owns the order things happen in:
//!
//! - a watch notification goes to the rules; if who syncs what changed (a project arrived, or its
//!   members changed) the protocol refreshes; the new events are pushed; and a connection that has
//!   a project it shouldn't any more is closed (its peer may connect again, for what's left).
//! - what Theater says of a connection goes to ntwk-peers, which has the protocol answer.
//!
//! The protocol calls into the rules (ntwk:sync/app) while it runs: nothing here holds state
//! across a call into another package.

#![no_std]

extern crate alloc;

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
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
#[import(module = "theater:simple/self", name = "panic")]
fn die(reason: String) -> Result<(), String>;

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
#[import(module = "ntwk:tickets/rules", name = "changed")]
fn rules_changed(after: u64) -> Value;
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
fn rules_status(ticket: String, status: String, as_runner: bool) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "assign")]
fn rules_assign(ticket: String, key: String) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "comment")]
fn rules_comment(ticket: String, text: String, as_runner: bool) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "link")]
fn rules_link(ticket: String, to: String, as_runner: bool) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "plan")]
fn rules_plan(ticket: String, targets: Vec<String>, text: String, as_runner: bool) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "review")]
fn rules_review(ticket: String, plan: String, verdict: String, text: String, as_runner: bool) -> Result<String, String>;
#[import(module = "ntwk:tickets/rules", name = "join")]
fn rules_join(project: String, via: String) -> Result<(), String>;
#[import(module = "ntwk:tickets/rules", name = "held")]
fn rules_held(id: String) -> bool;
#[import(module = "ntwk:tickets/rules", name = "heard")]
fn rules_heard() -> Value;
#[import(module = "ntwk:tickets/rules", name = "begun")]
fn rules_begun(scopes: Vec<String>) -> Vec<String>;
#[import(module = "ntwk:tickets/rules", name = "shared")]
fn rules_shared(key: String) -> Vec<String>;
#[import(module = "ntwk:tickets/rules", name = "noted")]
fn rules_noted(message: Vec<u8>) -> Value;

#[import(module = "ntwk:peers/connections", name = "setup")]
fn peers_setup(listen: String) -> Result<(), String>;
#[import(module = "ntwk:peers/connections", name = "add-peer")]
fn peers_add(address: String) -> bool;
#[import(module = "ntwk:peers/connections", name = "tick")]
fn peers_tick() -> bool;
#[import(module = "ntwk:peers/connections", name = "peers")]
fn peers_all() -> Value;
#[import(module = "ntwk:peers/connections", name = "accepted")]
fn peers_accepted(conn: String) -> Value;
#[import(module = "ntwk:peers/connections", name = "connected")]
fn peers_connected(conn: String, outcome: Value) -> Value;
#[import(module = "ntwk:peers/connections", name = "received")]
fn peers_received(conn: String, data: Vec<u8>) -> Value;
#[import(module = "ntwk:peers/connections", name = "closed")]
fn peers_closed(conn: String) -> bool;
#[import(module = "ntwk:peers/connections", name = "stored")]
fn peers_stored(events: Value) -> Value;
#[import(module = "ntwk:peers/connections", name = "refresh")]
fn peers_refresh() -> Value;
#[import(module = "ntwk:peers/connections", name = "send")]
fn peers_send(conn: String, data: Vec<u8>) -> Value;
#[import(module = "ntwk:peers/connections", name = "drop")]
fn peers_drop(conn: String, why: String) -> Value;

/// Whether setup has begun: before that there's no node to ask
static STARTED: StateCell<()> = StateCell::new();

/// By connection
static ROUNDS: StateCell<BTreeMap<String, Round>> = StateCell::new();

/// Where a connection is with being in step (see in_step)
#[derive(Default)]
struct Round {
    /// the peer has let this side in, and so has said what it syncs
    let_in: bool,
    /// what the peer was asked and may still answer, oldest first
    asked: VecDeque<Question>,
    /// one was answered, and nothing more was to come: this has all the peer had then
    whole: bool,
    /// how many questions there were, for each to be another
    questions: usize,
    /// how many times in_step has looked since the last
    looked: u32,
    /// how many went without an answer until the next: it may lack what it was asked for
    silent: usize,
    /// how often something came from it: also only that it has dealt with some of what it was sent
    came: u64,
}

struct Question {
    /// the start of a scope's id that it was asked for it under, which its answer names
    under: String,
    /// since it was asked, this side sent nothing for what came, so it asked for nothing more
    quiet: bool,
}

/// How many times in_step looks for a peer's answer before it asks something else too
const LOOKS: u32 = 20;
/// The lengths of `Question::under`, as the rules look out for them (rules/src/lib.rs, ASKED_FROM). Each side has
/// every other one, so a question isn't taken for an answer. They come round again: by then a question is as
/// many times LOOKS old as there are
const UNDER: core::ops::Range<usize> = 16..64;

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

fn number(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::U64(n)) => *n,
        Some(Value::U32(n)) => *n as u64,
        _ => 0,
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
    if STARTED.is_set() {
        Ok(())
    } else {
        Err("tickets core: not set up".to_string())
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

#[export(name = "ntwk:tickets/core.changed")]
fn changed(after: u64) -> Value {
    answer(ready().map(|_| rules_changed(after)), ValueType::Record("news".to_string()))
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
fn status(ticket: String, status: String, as_runner: bool) -> Value {
    string(ready().and_then(|_| rules_status(ticket, status, as_runner)))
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

#[export(name = "ntwk:tickets/core.plan")]
fn plan(ticket: String, targets: Vec<String>, text: String, as_runner: bool) -> Value {
    string(ready().and_then(|_| rules_plan(ticket, targets, text, as_runner)))
}

#[export(name = "ntwk:tickets/core.review")]
fn review(ticket: String, plan: String, verdict: String, text: String, as_runner: bool) -> Value {
    string(ready().and_then(|_| rules_review(ticket, plan, verdict, text, as_runner)))
}

#[export(name = "ntwk:tickets/core.join")]
fn join(project: String, via: String) -> Value {
    let r = ready().and_then(|_| rules_join(project, via));
    if r.is_ok() {
        // a project to sync with that key now: offer it, and reach any peer not yet connected
        peers_refresh();
        peers_tick();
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
        for p in items(Some(&peers_all())) {
            let theirs = match field(p, "key") {
                Some(Value::Option { value: Some(k), .. }) => text(Some(k)),
                _ => continue,
            };
            let active = items(field(p, "scopes")).iter().any(|sc| text(Some(sc)) == project);
            if active && (key.is_empty() || key == theirs) {
                peers_send(text(field(p, "conn")), format!("{}\n{}", ask.len(), ask).into_bytes());
            }
        }
        false
    });
    answer(r.map(Value::Bool), ValueType::Bool)
}

/// Whether this has all that the nodes it's connected to have. The protocol says nothing when two are in step, but
/// a peer can be asked something it always answers: told that there's nothing under a start of a scope's own id,
/// one that has that scope says so, as its genesis is there. It takes what it's sent in turn, so its answer comes after
/// all it had to say to what was sent before. If nothing came meanwhile that this side sent something for, there's nothing
/// more to come, of any scope. Else it's asked again: look until it's whole. An event that came meanwhile is here, and
/// asks for nothing: so others may go on writing.
///
/// It answers from what its own rules have read: one that's just up may have more in its store, and pushes that as it reads.
///
/// Each question is under a start of another length, and the answer names it. So one that's late isn't taken for
/// the next one's, before which there may have been more to come
#[export(name = "ntwk:tickets/core.in-step")]
fn in_step(afresh: bool) -> Value {
    let r = ready().map(|_| {
        let (all, heard) = (peers_all(), rules_heard());
        let peers = items(Some(&all));
        let (mut met, mut unasked, mut came, mut whole) = (0, 0, 0, number(field(&heard, "unread")) == 0);
        let conns: Vec<String> = peers.iter().map(|p| text(field(p, "conn"))).collect();
        forget_gone(&conns);
        for (p, conn) in peers.iter().zip(&conns) {
            let Some(Value::Option { value: Some(key), .. }) = field(p, "key") else {
                whole = false;
                continue;
            };
            let key = text(Some(key));
            met += 1;
            let scopes: Vec<String> = items(field(p, "scopes")).iter().map(|sc| text(Some(sc))).collect();
            if scopes.is_empty() {
                // one that hasn't let this side in will still say what it offers; and a node of mine takes up whatever
                // it's offered, so it will say that
                let let_in = ROUNDS.with(|rs| rs.get(conn).is_some_and(|r| r.let_in));
                if !let_in || (key == rules_me() && !rules_shared(key).is_empty()) {
                    whole = false;
                } else {
                    unasked += 1;
                }
                continue;
            }
            let mine = rules_begun(scopes.clone());
            let question = ROUNDS.with_mut(|rs| {
                let r = rs.entry(conn.clone()).or_default();
                if afresh {
                    r.whole = false;
                    r.asked.iter_mut().for_each(|q| q.quiet = false);
                }
                whole &= r.whole;
                came += if r.whole { 0 } else { r.came };
                r.looked += 1;
                let late = !r.asked.is_empty() && r.looked > LOOKS;
                if r.whole || !(afresh || late || r.asked.is_empty()) {
                    return None;
                }
                r.silent += late as usize;
                // first one that's whole here, as the peer likely has it too. If it says nothing, it may lack that, or
                // still be reading its store
                let mut those = mine.iter().chain(scopes.iter().filter(|s| !mine.contains(s)));
                let scope = those.nth(r.silent % scopes.len())?;
                let initiator = matches!(field(p, "initiator"), Some(Value::Bool(true)));
                let under = &scope[..UNDER.start + (2 * r.questions + initiator as usize) % UNDER.len()];
                r.questions += 1;
                r.looked = 0;
                // it would be taken for this one's answer, if it's still to come
                r.asked.retain(|q| q.under != under);
                r.asked.push_back(Question { under: under.to_string(), quiet: true });
                Some(format!("range {} {} {} 0", scope, under, "0".repeat(64)))
            });
            if let Some(q) = question {
                peers_send(conn.clone(), format!("{}\n{}", q.len(), q).into_bytes());
            }
        }
        Value::Record {
            type_name: "step".to_string(),
            fields: vec![
                ("peers".to_string(), Value::U32(peers.len() as u32)),
                ("met".to_string(), Value::U32(met)),
                ("unasked".to_string(), Value::U32(unasked)),
                ("whole".to_string(), Value::Bool(whole)),
                ("events".to_string(), Value::U64(number(field(&heard, "events")))),
                ("unread".to_string(), Value::U64(number(field(&heard, "unread")))),
                ("came".to_string(), Value::U64(came)),
            ],
        }
    });
    answer(r, ValueType::Record("step".to_string()))
}

/// Drop what's kept of connections other than these
fn forget_gone(conns: &[String]) {
    ROUNDS.with_mut(|rs| rs.retain(|c, _| conns.contains(c)));
}

/// Whether these bytes are another's question, as in_step asks it, and nothing else. Answering it asks for nothing,
/// so two that ask each other at once needn't both start over, again and again
fn is_question(data: &[u8]) -> bool {
    let Some((len, frame)) = core::str::from_utf8(data).ok().and_then(|t| t.split_once('\n')) else { return false };
    let words: Vec<&str> = frame.split(' ').collect();
    let ["range", scope, under, sum, "0"] = words[..] else { return false };
    len.parse() == Ok(frame.len()) && UNDER.contains(&under.len()) && scope.starts_with(under) && sum.len() == 64 && sum.bytes().all(|b| b == b'0')
}

// ── ntwk:tickets/peers ─────────────────────────────────────────────────────────

#[export(name = "ntwk:tickets/peers.setup")]
fn setup(node: String, listen: String) -> Value {
    string((|| {
        STARTED.set(());
        ROUNDS.set(BTreeMap::new());
        register()?;
        let me = rules_setup(node, self_id())?;
        peers_setup(listen.clone())?;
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
    if ready().is_ok() {
        peers_add(address);
    }
    unit(Ok(()))
}

#[export(name = "ntwk:tickets/peers.tick")]
fn tick() -> Value {
    if ready().is_ok() {
        peers_tick();
        // one may be gone with no word of it
        forget_gone(&items(Some(&peers_all())).iter().map(|p| text(field(p, "conn"))).collect::<Vec<_>>());
    }
    unit(Ok(()))
}

#[export(name = "ntwk:tickets/peers.connected")]
fn connected() -> Value {
    let peers = match ready() {
        Ok(()) => peers_all(),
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
        for p in items(Some(&peers_all())) {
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

/// What ntwk-peers answers for a connection, as Theater is answered. What it did isn't needed here
fn opened(r: Value) -> Value {
    unit(match r {
        Value::Result { value: Err(e), .. } => Err(text(Some(&e))),
        _ => Ok(()),
    })
}

#[export(name = "theater:simple/tcp-client.handle-connection")]
fn handle_connection(conn: String) -> Value {
    opened(peers_accepted(conn))
}

#[export(name = "theater:simple/tcp-client.handle-connection-transfer")]
fn handle_connection_transfer(conn: String) -> Value {
    peers_drop(conn, "handed over, and this actor takes none".to_string());
    unit(Ok(()))
}

#[export(name = "theater:simple/tcp-client.on-connect")]
fn on_connect(conn: String, outcome: Value) -> Value {
    opened(peers_connected(conn, outcome))
}

#[export(name = "theater:simple/tcp-client.on-data")]
fn on_data(conn: String, data: Vec<u8>) -> Value {
    let question = is_question(&data);
    // a peer says how much it takes once it has let this side in, and with that what it syncs
    let lets_in = ready().is_ok() && !ROUNDS.with(|rs| rs.get(&conn).is_some_and(|r| r.let_in)) && data.windows(6).any(|w| w == b"want +");
    let done = peers_received(conn.clone(), data);
    let quiet = question || number(field(&done, "sent")) == 0;
    let heard = rules_heard();
    if ROUNDS.is_set() {
        ROUNDS.with_mut(|rs| {
            let r = rs.entry(conn).or_default();
            r.let_in |= lets_in;
            // one that asks and doesn't answer isn't at anything for this side
            r.came += !question as u64;
            r.asked.iter_mut().for_each(|q| q.quiet &= quiet);
            for under in items(field(&heard, "listed")).iter().map(|u| text(Some(u))) {
                if let Some(n) = r.asked.iter().position(|q| q.under == under) {
                    r.whole |= r.asked[n].quiet;
                    // it answers in turn: what it was asked before, it won't
                    r.asked.drain(..=n);
                }
            }
        });
    }
    unit(Ok(()))
}

#[export(name = "theater:simple/tcp-client.on-close")]
fn on_close(conn: String, _reason: String) -> Value {
    if ROUNDS.is_set() {
        ROUNDS.with_mut(|rs| rs.remove(&conn));
    }
    peers_closed(conn);
    unit(Ok(()))
}

/// The node's watch: the rules place what arrived, then it's synced
#[export(name = "theater:simple/message-server-client.handle-send")]
fn handle_send(message: Vec<u8>) -> Value {
    if ready().is_err() {
        return unit(Ok(()));
    }
    let noted = rules_noted(message);
    if let Some(Value::Option { value: Some(why), .. }) = field(&noted, "failed") {
        // going on would be without those events, and no one would know. The one the root starts next reads
        // them all again
        let why = format!("couldn't read what the node stored: {}", text(Some(why)));
        log(format!("tickets-core: {}", why));
        let _ = die(why.clone());
        return unit(Err(why));
    }
    let policy = matches!(field(&noted, "policy"), Some(Value::Bool(true)));
    if policy {
        peers_refresh();
    }
    if let Some(events) = field(&noted, "events") {
        if !items(Some(events)).is_empty() {
            peers_stored(events.clone());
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
    for p in items(Some(&peers_all())) {
        let Some(Value::Option { value: Some(key), .. }) = field(p, "key") else { continue };
        let shared = rules_shared(text(Some(key)));
        if items(field(p, "scopes")).iter().any(|sc| !shared.contains(&text(Some(sc)))) {
            peers_drop(text(field(p, "conn")), "no longer a member of a project".to_string());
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
