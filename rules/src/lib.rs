//! The rules of projects and tickets, as a packr package: see rules.pact for the events, which of
//! them count, and their order.
//!
//! It keeps every event this node holds, by project. ntwk-causal hands it each once its parents have
//! been, so it judges each once, by the accepted events it descends from (`Project::deliver`). It learns
//! of events from the node's watch only (the tickets core passes each notification to `noted`), so an
//! event this node writes counts when the node has stored it, like any other. What it accepts it has
//! ntwk-accepting write, as a ntwk of this node's own.
//!
//! Ids and keys are bare hex in here, as in all this exports. They're named with their algorithm in
//! bodies, and by the node.

#![no_std]

extern crate alloc;

use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use packr_guest::{export, import, pack_types, Value, ValueType};
use theater_guest::StateCell;

packr_guest::setup_guest!();

pack_types!(file = "rules.pact");

#[import(module = "theater:simple/self", name = "log")]
fn log(msg: String);
#[import(module = "theater:simple/keys", name = "sign")]
fn key_sign(name: String, data: Vec<u8>) -> Result<String, String>;
#[import(module = "theater:simple/random", name = "random-u64")]
fn random_u64() -> u64;

#[import(module = "ntwk:client/node", name = "use")]
fn node_use(node: String) -> Result<(), String>;
#[import(module = "ntwk:client/node", name = "key")]
fn node_key(name: String) -> Result<String, String>;
#[import(module = "ntwk:client/node", name = "publish")]
fn node_publish(key: String, sm: Value, parents: Vec<String>, body: Vec<u8>) -> Result<String, String>;
#[import(module = "ntwk:client/node", name = "admit")]
fn node_admit(file: Vec<u8>) -> Result<String, String>;
#[import(module = "ntwk:client/node", name = "files")]
fn node_files(ids: Vec<String>) -> Value;
#[import(module = "ntwk:client/node", name = "events")]
fn node_events(ids: Vec<String>) -> Value;
#[import(module = "ntwk:client/node", name = "watch")]
fn node_watch(watcher: String, sms: Value, since: Value) -> Result<String, String>;
#[import(module = "ntwk:client/identity", name = "vouch")]
fn node_vouch(person: String) -> Result<Vec<u8>, String>;
#[import(module = "ntwk:accepting/output", name = "accept")]
fn write_accepts(input: String, rules: String, events: Value) -> Result<String, String>;
#[import(module = "ntwk:accepting/output", name = "id")]
fn output(input: String, rules: String) -> Result<String, String>;
#[import(module = "ntwk:client/events", name = "read")]
fn read_event(text: Vec<u8>) -> Value;
#[import(module = "ntwk:client/events", name = "notification")]
fn notification(message: Vec<u8>) -> Value;
#[import(module = "ntwk:causal/delivery", name = "take")]
fn causal_take(ntwk: String, events: Value) -> Value;

/// The key I write with, and my nodes prove themselves with
const KEY: &str = "ntwk-me";
/// A runner's own key: what it signs for its agents with
const RUNNER_KEY: &str = "ntwk-runner";
/// The key of the agent that coordinates the others for me: what it signs with
const COORDINATOR_KEY: &str = "ntwk-coordinator";
/// These rules, as their output names them. **What counts changed? Then so must this number:** the output of
/// the old rules stays what it was, and the new ones write another
const RULES: &str = "tickets 2";
/// The names they had before. A node that ran those still holds their outputs, which are no one's tickets
const FORMER: [&str; 1] = ["tickets 1"];
const STATUSES: [&str; 4] = ["open", "in-progress", "done", "closed"];
/// What a review may say of a plan. An approval is the one that says to go on with it
const VERDICTS: [&str; 3] = ["approve", "changes", "ask"];
/// The longest name, title or ref, in bytes
const MAX_NAME: usize = 64;
const MAX_LINE: usize = 1024;
/// What ids and keys are named with, outside of here
const ID: &str = "sha256:";
const ED25519: &str = "ed25519:";
/// The shortest start of a scope's id that the core asks for it under (core/src/lib.rs, in_step). Syncing by
/// itself never gets as far as one this long
const ASKED_FROM: usize = 16;

// ── state ───────────────────────────────────────────────────────────────────

struct Ev {
    id: String,
    /// the ntwk it's in: its project's id
    ntwk: String,
    author: String,
    kind: String,
    /// its head's lines, by their first word: the first of each
    fields: BTreeMap<String, String>,
    /// a project's genesis: the members it names
    members: Vec<String>,
    /// a plan: the repos it changes, by name
    targets: Vec<String>,
    /// what follows its head
    rest: String,
    parents: Vec<String>,
    /// once delivered: the accepted events it follows, its parents or, for one that doesn't count,
    /// what that follows. If it's accepted, its accept's parents are it and these ones' accepts
    follows: BTreeSet<String>,
    /// once accepted: where it is in the order
    depth: Option<u32>,
}

impl Ev {
    fn get(&self, name: &str) -> &str {
        self.fields.get(name).map_or("", |v| v)
    }

    /// The key it names on this line, or ""
    fn key(&self, name: &str) -> &str {
        bare(ED25519, self.get(name))
    }

    /// The id it names on this line, or ""
    fn id(&self, name: &str) -> &str {
        bare(ID, self.get(name))
    }
}

/// What a project's accepted events make of it: all of them, or the ones an author had seen
#[derive(Clone, Default)]
struct Sight {
    members: BTreeSet<String>,
    managers: BTreeSet<String>,
    tickets: BTreeMap<String, Ticket>,
}

#[derive(Clone)]
struct Ticket {
    reporter: String,
    status: String,
    /// None: no one yet
    assignee: Option<String>,
    /// its plans
    plans: BTreeSet<String>,
    /// the last of them, and how it stands: approved once any review of it is, and else as the last one says
    plan: Option<String>,
    verdict: Option<String>,
    /// what happened to it, in order, by id
    changes: Vec<String>,
}

impl Sight {
    /// The next accepted event, in order
    fn apply(&mut self, e: &Ev) {
        match e.kind.as_str() {
            "project" => {
                self.members.extend(e.members.iter().map(|m| bare(ED25519, m)).filter(|m| !m.is_empty()).map(|m| m.to_string()));
                self.members.insert(e.author.clone());
            }
            "add" => {
                self.members.insert(e.key("key").to_string());
            }
            "remove" => {
                self.members.remove(e.key("key"));
                self.managers.remove(e.key("key"));
            }
            // not of one who was removed at the same moment
            "manager" if self.members.contains(e.key("key")) => {
                self.managers.insert(e.key("key").to_string());
            }
            "ticket" => {
                self.tickets.insert(e.id.clone(), Ticket { reporter: e.author.clone(), status: "open".to_string(), assignee: None, plans: BTreeSet::new(), plan: None, verdict: None, changes: Vec::new() });
            }
            "status" | "assign" | "comment" | "link" | "plan" | "plan-review" => {
                let Some(t) = self.tickets.get_mut(e.id("ticket")) else { return };
                match e.kind.as_str() {
                    "status" => t.status = e.get("status").to_string(),
                    "assign" => t.assignee = Some(e.key("key").to_string()),
                    "plan" => {
                        t.plans.insert(e.id.clone());
                        t.plan = Some(e.id.clone());
                        t.verdict = None;
                    }
                    // one of an earlier plan says nothing of this one, and nothing but a newer plan ends an approval
                    "plan-review" if t.plan.as_deref() == Some(e.id("plan")) && t.verdict.as_deref() != Some("approve") => t.verdict = Some(e.get("verdict").to_string()),
                    _ => {}
                }
                t.changes.push(e.id.clone());
            }
            _ => {}
        }
    }

    /// Whether this key may set a ticket's status and assignee, in a project of this creator's
    fn runs(&self, key: &str, ticket: &Ticket, creator: &str) -> bool {
        ticket.reporter == key || ticket.assignee.as_deref() == Some(key) || creator == key || self.managers.contains(key)
    }
}

/// A project: a ntwk, and what these rules accept of it
struct Project {
    id: String,
    /// every event of it this node holds, delivered or not: what syncs
    ids: BTreeSet<String>,
    events: BTreeMap<String, Ev>,
    /// the accepted ones, in order
    order: BTreeSet<(u32, String)>,
    /// the accepted events nothing accepted follows
    heads: BTreeSet<String>,
    /// the same of each chain: its members' (by the project's id: the genesis, add, remove, manager) and each
    /// ticket's (by its id). What's written follows its chains, not the whole project, so one ticket is read alone
    chains: BTreeMap<String, BTreeSet<String>>,
    /// what all of them make of it
    now: Sight,
    /// one was accepted before others in the order: `now` isn't so until it's made again
    stale: bool,
    /// its tickets, each with when something last happened to it (`State::count`)
    touched: BTreeMap<String, u64>,
    /// the keys it's being joined through, until its genesis arrives
    via: BTreeSet<String>,
    /// another node of mine has it
    taken: bool,
}

/// Whether this is a project's genesis, if it's a genesis
fn begins(e: &Ev) -> bool {
    e.kind == "project" && !e.get("name").is_empty()
}

impl Project {
    fn new(id: &str) -> Self {
        Project {
            id: id.to_string(),
            ids: BTreeSet::new(),
            events: BTreeMap::new(),
            order: BTreeSet::new(),
            heads: BTreeSet::new(),
            chains: BTreeMap::new(),
            now: Sight::default(),
            stale: false,
            touched: BTreeMap::new(),
            via: BTreeSet::new(),
            taken: false,
        }
    }

    /// Its genesis, once here, if it's a project's
    fn genesis(&self) -> Option<&Ev> {
        self.events.get(&self.id).filter(|e| e.depth.is_some())
    }

    fn here(&self) -> bool {
        self.genesis().is_some()
    }

    fn creator(&self) -> &str {
        self.genesis().map_or("", |g| &g.author)
    }

    /// The chain an event is of: its members' or a ticket's
    fn chain<'a>(&'a self, e: &'a Ev) -> &'a str {
        match e.kind.as_str() {
            "project" | "add" | "remove" | "manager" => &self.id,
            "ticket" => &e.id,
            _ => e.id("ticket"),
        }
    }

    /// What an event follows that's written now: the heads of its members' chain and, of one on a ticket, its
    fn parents(&self, ticket: Option<&str>) -> Vec<String> {
        let chain = |c: &str| self.chains.get(c).into_iter().flatten().cloned();
        chain(&self.id).chain(ticket.into_iter().flat_map(chain)).collect()
    }

    /// Judge an event whose parents have all been: ntwk-causal's order. It's judged by what it follows,
    /// so once is enough
    fn deliver(&mut self, id: &str) {
        let Some(e) = self.events.get(id) else { return };
        let mut follows = BTreeSet::new();
        for p in e.parents.iter().filter_map(|p| self.events.get(p)) {
            match p.depth {
                Some(_) => follows.extend([p.id.clone()]),
                None => follows.extend(p.follows.iter().cloned()),
            }
        }
        let counts = if e.id == self.id { begins(e) } else { self.here() && self.judge(e, &self.seen(&follows)) };
        let depth = follows.iter().filter_map(|f| self.events[f].depth).max().map_or(0, |d| d + 1);
        if counts {
            for f in &follows {
                self.heads.remove(f);
            }
            self.heads.insert(id.to_string());
            let chain = self.chain(&self.events[id]).to_string();
            let heads = self.chains.entry(chain).or_default();
            heads.retain(|h| !follows.contains(h));
            heads.insert(id.to_string());
            self.order.insert((depth, id.to_string()));
            if self.order.last().map_or(false, |(_, last)| last == id) && !self.stale {
                self.now.apply(&self.events[id]);
            } else {
                self.stale = true;
            }
        }
        let e = self.events.get_mut(id).unwrap();
        e.depth = counts.then_some(depth);
        e.follows = follows;
    }

    /// An accepted event as ntwk-accepting writes its accept; none for one that was rejected
    fn accept(&self, id: &str) -> Option<Value> {
        let e = self.events.get(id).filter(|e| e.depth.is_some())?;
        Some(rec("accepted", vec![("event", s(&format!("{}{}", ID, id))), ("follows", strings(&named(e.follows.iter().cloned())))]))
    }

    /// Something happened to an accepted event's ticket, wherever in the order it is: to no other, as what
    /// one event says is of one ticket
    fn touch(&mut self, id: &str, at: u64) {
        let Some(e) = self.events.get(id).filter(|e| e.depth.is_some()) else { return };
        let ticket = if e.kind == "ticket" { e.id.as_str() } else { e.id("ticket") };
        if !ticket.is_empty() {
            self.touched.insert(ticket.to_string(), at);
        }
    }

    /// What the accepted events make of it, after some came before others
    fn settle(&mut self) {
        if self.stale {
            self.now = self.sight(self.order.iter());
            self.stale = false;
        }
    }

    fn sight<'a>(&self, order: impl Iterator<Item = &'a (u32, String)>) -> Sight {
        let mut sight = Sight::default();
        for (_, id) in order {
            sight.apply(&self.events[id]);
        }
        sight
    }

    /// What an author had seen, who follows these: they, and all the accepted events they descend from
    fn seen(&self, follows: &BTreeSet<String>) -> Cow<'_, Sight> {
        if !self.stale && self.heads.is_subset(follows) {
            return Cow::Borrowed(&self.now);
        }
        let mut past = BTreeSet::new();
        let mut todo: Vec<&String> = follows.iter().collect();
        while let Some(id) = todo.pop() {
            let e = &self.events[id];
            if past.insert((e.depth.unwrap_or(0), id.clone())) {
                todo.extend(&e.follows);
            }
        }
        Cow::Owned(self.sight(past.iter()))
    }

    /// Whether an event counts, by what its author had seen
    fn judge(&self, e: &Ev, seen: &Sight) -> bool {
        // the node has checked its signature, so it has an author: but nothing below is to rest on that
        if !is_hex(&e.author) || !seen.members.contains(&e.author) {
            return false;
        }
        match e.kind.as_str() {
            "add" | "remove" => !e.key("key").is_empty(),
            "manager" => e.author == self.creator() && seen.members.contains(e.key("key")),
            "ticket" => !e.get("title").is_empty(),
            "status" | "assign" | "comment" | "link" | "plan" | "plan-review" => {
                let Some(t) = seen.tickets.get(e.id("ticket")) else { return false };
                match e.kind.as_str() {
                    "status" => STATUSES.contains(&e.get("status")) && seen.runs(&e.author, t, self.creator()),
                    "assign" => seen.members.contains(e.key("key")) && seen.runs(&e.author, t, self.creator()),
                    "comment" => !e.rest.trim().is_empty(),
                    "plan" => !e.targets.is_empty() && e.targets.iter().all(|t| is_repo(t)) && !e.rest.trim().is_empty(),
                    "plan-review" => VERDICTS.contains(&e.get("verdict")) && t.plans.contains(e.id("plan")),
                    _ => !e.get("ref").is_empty(),
                }
            }
            _ => false,
        }
    }

    /// Whether it syncs with a peer that has this key. One being joined does only with who it's
    /// joined through: my other nodes needn't wait for a project that may never come
    fn syncs(&self, key: &str, me: &str) -> bool {
        if self.here() {
            key == me || self.now.members.contains(key)
        } else {
            self.via.contains(key) || (self.taken && key == me)
        }
    }
}

struct State {
    /// my key: my nodes know each other by it, whoever signs
    me: String,
    /// the coordinator's key, if everything written here is signed with that
    coordinator: Option<String>,
    /// by id. One whose genesis isn't here yet too: its events may be stored before it, and wait
    projects: BTreeMap<String, Project>,
    /// this node has its key, to sign what counts with
    produces: bool,
    /// each ntwk the node told of
    told: BTreeSet<String>,
    /// for each of those, the ones these rules write of it, and the ones they wrote by their former names: what
    /// they accept, if it's a project
    outputs: BTreeSet<String>,
    /// events of mine asked about, and whether a peer has shown it holds them
    asked: BTreeMap<String, bool>,
    /// events the node took from peers, and has yet to tell of
    unread: BTreeSet<String>,
    /// the starts of a scope's own id it was listed under (see heard)
    listed: Vec<String>,
    /// how many times these rules learned of events
    count: u64,
}

static STATE: StateCell<State> = StateCell::new();

// ── values ──────────────────────────────────────────────────────────────────

fn s(x: &str) -> Value {
    Value::String(x.to_string())
}

fn strings(v: &[String]) -> Value {
    Value::List { elem_type: ValueType::String, items: v.iter().map(|x| s(x)).collect() }
}

fn rec(name: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Record { type_name: name.to_string(), fields: fields.into_iter().map(|(n, v)| (n.to_string(), v)).collect() }
}

fn list(t: &str, items: Vec<Value>) -> Value {
    Value::List { elem_type: ValueType::Record(t.to_string()), items }
}

fn field<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    match v {
        Value::Record { fields, .. } => fields.iter().find(|(n, _)| n == name).map(|(_, v)| v),
        _ => None,
    }
}

fn items(v: &Value) -> &[Value] {
    match v {
        Value::List { items, .. } => items,
        _ => &[],
    }
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(x)) => x.clone(),
        _ => String::new(),
    }
}

fn texts(v: Option<&Value>) -> Vec<String> {
    v.map(|l| items(l).iter().map(|x| text(Some(x))).collect()).unwrap_or_default()
}

fn as_bytes(v: Option<&Value>) -> Vec<u8> {
    v.and_then(Value::as_bytes).unwrap_or_default().into_owned()
}

/// The ok of a result value
fn ok(v: Value) -> Result<Value, String> {
    match v {
        Value::Result { value: Ok(v), .. } => Ok(*v),
        Value::Result { value: Err(e), .. } => Err(text(Some(&e))),
        other => Err(format!("{:?}", other)),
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

fn is_hex(x: &str) -> bool {
    x.len() == 64 && x.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// An id or a key without its algorithm's name, or "" if it isn't one of that
fn bare<'a>(algorithm: &str, x: &'a str) -> &'a str {
    x.strip_prefix(algorithm).filter(|h| is_hex(h)).unwrap_or("")
}

/// Ids as the node has them
fn named(ids: impl IntoIterator<Item = String>) -> Vec<String> {
    ids.into_iter().map(|id| format!("{}{}", ID, id)).collect()
}

fn unhex(h: &str) -> Option<Vec<u8>> {
    if h.len() % 2 != 0 {
        return None;
    }
    let n = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    h.as_bytes().chunks(2).map(|p| Some(n(p[0])? << 4 | n(p[1])?)).collect()
}

fn set_up() -> Result<(), String> {
    if STATE.is_set() {
        Ok(())
    } else {
        Err("tickets rules: not set up".to_string())
    }
}

/// A head line's value: one line, nothing that would read as another line
fn one_line(what: &str, x: &str, most: usize) -> Result<String, String> {
    let x = x.trim();
    if x.is_empty() || x.len() > most || x.contains('\n') || x.contains('\r') {
        return Err(format!("{} is one line, at most {} bytes", what, most));
    }
    Ok(x.to_string())
}

fn a_key(x: &str) -> Result<(), String> {
    if is_hex(x) {
        Ok(())
    } else {
        Err(format!("a key is 64 hex, not {}", x))
    }
}

/// A repo's name, as ntwk-agents has them: letters, digits, -, _ and . only, and at most 64 of them. Not a path, which is one machine's, as a
/// plan is read on all; nor a branch or a PR of it
fn is_repo(x: &str) -> bool {
    x.len() <= MAX_NAME && !matches!(x, "" | "." | "..") && !x.starts_with('-') && x.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// An event as ntwk-client read it, as these rules see it
fn read(e: &Value) -> Ev {
    let body = as_bytes(field(e, "body"));
    let body = String::from_utf8_lossy(&body);
    let (head, rest) = body.split_once("\n\n").unwrap_or((&body, ""));
    let (mut fields, mut members, mut targets) = (BTreeMap::new(), Vec::new(), Vec::new());
    for line in head.lines() {
        if let Some((k, v)) = line.split_once(' ') {
            if k == "member" {
                members.push(v.to_string());
            }
            if k == "target" {
                targets.push(v.to_string());
            }
            fields.entry(k.to_string()).or_insert_with(|| v.to_string());
        }
    }
    Ev {
        id: bare(ID, &text(field(e, "id"))).to_string(),
        ntwk: bare(ID, &text(field(e, "sm"))).to_string(),
        author: bare(ED25519, &text(field(e, "author"))).to_string(),
        kind: fields.get("kind").cloned().unwrap_or_default(),
        fields,
        members,
        targets,
        rest: rest.to_string(),
        parents: texts(field(e, "parents")).iter().map(|p| bare(ID, p).to_string()).collect(),
        follows: BTreeSet::new(),
        depth: None,
    }
}

fn project_value(p: &Project) -> Value {
    let g = p.genesis();
    let sorted = |keys: &BTreeSet<String>| strings(&keys.iter().cloned().collect::<Vec<_>>());
    rec(
        "project",
        vec![
            ("id", s(&p.id)),
            ("name", s(g.map_or("", |g| g.get("name")))),
            ("author", s(p.creator())),
            ("members", sorted(&p.now.members)),
            ("managers", sorted(&p.now.managers)),
            ("tickets", Value::U32(p.now.tickets.len() as u32)),
            ("here", Value::Bool(g.is_some())),
        ],
    )
}

fn ticket_value(p: &Project, id: &str, t: &Ticket) -> Value {
    let e = &p.events[id];
    let count = |kind: &str| Value::U32(t.changes.iter().filter(|c| p.events[*c].kind == kind).count() as u32);
    rec(
        "ticket",
        vec![
            ("id", s(id)),
            ("was", s(e.id("was"))),
            ("project", s(&p.id)),
            ("parent", s(e.id("parent-ticket"))),
            ("title", s(e.get("title"))),
            ("body", s(&e.rest)),
            ("reporter", s(&t.reporter)),
            ("owner", s(e.key("owner"))),
            ("assignee", s(t.assignee.as_deref().unwrap_or(""))),
            ("status", s(&t.status)),
            ("plan", s(t.plan.as_deref().unwrap_or(""))),
            ("verdict", s(t.verdict.as_deref().unwrap_or(""))),
            ("comments", count("comment")),
            ("links", count("link")),
        ],
    )
}

fn changes_value(p: &Project, t: &Ticket) -> Value {
    list("change", t.changes.iter().map(|c| change_value(&p.events[c])).collect())
}

fn change_value(e: &Ev) -> Value {
    let said = match e.kind.as_str() {
        "status" => e.get("status"),
        "assign" => e.key("key"),
        "link" => e.get("ref"),
        _ => &e.rest,
    };
    rec(
        "change",
        vec![
            ("id", s(&e.id)),
            ("author", s(&e.author)),
            ("kind", s(&e.kind)),
            ("text", s(said)),
            ("targets", strings(if e.kind == "plan" { &e.targets } else { &[] })),
            ("plan", s(if e.kind == "plan-review" { e.id("plan") } else { "" })),
            ("verdict", s(if e.kind == "plan-review" { e.get("verdict") } else { "" })),
            ("parents", strings(&e.parents)),
            ("depth", Value::U32(e.depth.unwrap_or(0))),
        ],
    )
}

/// Write an event of a project, or, with none, the genesis of a new one: answers its id
fn publish(key: &str, project: Option<&str>, parents: Vec<String>, body: String) -> Result<String, String> {
    let sm = Value::Option { inner_type: ValueType::String, value: project.map(|p| Box::new(Value::String(format!("{}{}", ID, p)))) };
    node_publish(key.to_string(), sm, named(parents), body.into_bytes()).map(|id| bare(ID, &id).to_string())
}

/// The key an event is signed with, by name
fn signer(as_runner: bool) -> &'static str {
    if as_runner {
        RUNNER_KEY
    } else if STATE.is_set() && STATE.with(|st| st.coordinator.is_some()) {
        COORDINATOR_KEY
    } else {
        KEY
    }
}

/// Of a project this key (mine, my coordinator's or my runner's) may write in. A new event follows its chains'
/// heads, all that's accepted of them, so what it's judged by is its members and its ticket as they are now
fn in_project<T>(project: &str, who: &str, f: impl FnOnce(&Project) -> Result<T, String>) -> Result<T, String> {
    set_up()?;
    STATE.with(|st| {
        let p = st.projects.get(project).filter(|p| p.here()).ok_or("no such project")?;
        if !p.now.members.contains(who) {
            let name = p.genesis().map_or("", |g| g.get("name"));
            return Err(if who == st.me {
                format!("you aren't a member of {}", name)
            } else {
                let whose = if st.coordinator.as_deref() == Some(who) { "coordinator" } else { "runner" };
                format!("the {} isn't a member of {}: `ntwk-tickets project add {} {}` adds it", whose, name, &project[..12], who)
            });
        }
        f(p)
    })
}

/// Who writes with one of my keys
fn public(key: &str) -> Result<String, String> {
    if key == KEY {
        Ok(my_key())
    } else {
        node_key(key.to_string()).map(|k| bare(ED25519, &k).to_string())
    }
}

/// Write an event of a project, if `may` has nothing against it: of its members' chain, or of a ticket's
fn write(project: &str, ticket: Option<&str>, key: &str, body: String, may: impl FnOnce(&Project) -> Result<(), String>) -> Result<String, String> {
    let parents = in_project(project, &public(key)?, |p| may(p).map(|_| p.parents(ticket)))?;
    publish(key, Some(project), parents, body)
}

/// Write an event of a ticket: with `runs`, only as one who may set its status and assignee
fn write_on(ticket: &str, key: &str, runs: bool, kind: &str, rest: &str, may: impl FnOnce(&Project) -> Result<(), String>) -> Result<String, String> {
    set_up()?;
    let project = STATE.with(|st| st.projects.values().find(|p| p.now.tickets.contains_key(ticket)).map(|p| p.id.clone())).ok_or("no such ticket")?;
    let who = public(key)?;
    write(&project, Some(ticket), key, format!("kind {}\nticket {}{}\n{}", kind, ID, ticket, rest), |p| {
        if runs && !p.now.runs(&who, &p.now.tickets[ticket], p.creator()) {
            return Err("only its reporter, its assignee, and the project's creator and managers may do that".to_string());
        }
        may(p)
    })
}

/// The project has this member
fn has(p: &Project, key: &str) -> Result<(), String> {
    if p.now.members.contains(key) {
        Ok(())
    } else {
        Err(format!("{} isn't a member of its project: add it first", &key[..8]))
    }
}

// ── ntwk:tickets/rules ──────────────────────────────────────────────────────

#[export(name = "ntwk:tickets/rules.setup")]
fn setup(node: String, watcher: String) -> Value {
    string((|| {
        node_use(node)?;
        let me = bare(ED25519, &node_key(KEY.to_string())?).to_string();
        // This node is mine, whoever signs: so what it writes of its own is my node's word. One whose key
        // isn't here is still a store, for me to read and write; what counts is written once the key is back
        let produces = match node_vouch(KEY.to_string()) {
            Ok(_) => true,
            Err(e) => {
                log(format!("tickets-rules: not writing what counts: {}", e));
                false
            }
        };
        STATE.set(State { me: me.clone(), coordinator: None, projects: BTreeMap::new(), produces, told: BTreeSet::new(), outputs: BTreeSet::new(), asked: BTreeMap::new(), unread: BTreeSet::new(), listed: Vec::new(), count: 0 });
        // every event from the first, and the ones still to come
        let every = Value::Option { inner_type: ValueType::List(Box::new(ValueType::String)), value: None };
        let since = Value::Option { inner_type: ValueType::U64, value: Some(Box::new(Value::U64(0))) };
        node_watch(watcher, every, since)?;
        Ok(me)
    })())
}

fn my_key() -> String {
    if STATE.is_set() {
        STATE.with(|st| st.me.clone())
    } else {
        String::new()
    }
}

#[export(name = "ntwk:tickets/rules.me")]
fn me() -> String {
    my_key()
}

/// Sign everything from now on with the coordinator's key, made if there's none yet
#[export(name = "ntwk:tickets/rules.as-coordinator")]
fn as_coordinator() -> Value {
    string((|| {
        set_up()?;
        let key = public(COORDINATOR_KEY)?;
        STATE.with_mut(|st| st.coordinator = Some(key.clone()));
        Ok(key)
    })())
}

#[export(name = "ntwk:tickets/rules.writer")]
fn writer() -> String {
    who_writes()
}

/// The coordinator, if it signs, or me
fn who_writes() -> String {
    if STATE.is_set() {
        STATE.with(|st| st.coordinator.clone().unwrap_or_else(|| st.me.clone()))
    } else {
        String::new()
    }
}

#[export(name = "ntwk:tickets/rules.projects")]
fn projects() -> Value {
    let items = if STATE.is_set() {
        STATE.with(|st| st.projects.values().filter(|p| p.here() || p.taken || !p.via.is_empty()).map(project_value).collect())
    } else {
        Vec::new()
    };
    list("project", items)
}

#[export(name = "ntwk:tickets/rules.tickets")]
fn tickets() -> Value {
    let items = if STATE.is_set() {
        STATE.with(|st| st.projects.values().flat_map(|p| p.now.tickets.iter().map(move |(id, t)| ticket_value(p, id, t))).collect())
    } else {
        Vec::new()
    };
    list("ticket", items)
}

#[export(name = "ntwk:tickets/rules.changes")]
fn changes(ticket: String) -> Value {
    let r = set_up().and_then(|_| {
        STATE.with(|st| {
            let (p, t) = st.projects.values().find_map(|p| p.now.tickets.get(&ticket).map(|t| (p, t))).ok_or("no such ticket")?;
            Ok(changes_value(p, t))
        })
    });
    answer(r, ValueType::List(Box::new(ValueType::Record("change".to_string()))))
}

#[export(name = "ntwk:tickets/rules.changed")]
fn changed(after: u64) -> Value {
    let whole = |p: &Project, id: &String| p.now.tickets.get(id).map(|t| rec("whole", vec![("ticket", ticket_value(p, id, t)), ("changes", changes_value(p, t))]));
    let (now, tickets) = if STATE.is_set() {
        STATE.with(|st| {
            let since = |p: &Project| p.touched.iter().filter(|(_, at)| **at > after).filter_map(|(id, _)| whole(p, id)).collect::<Vec<_>>();
            (st.count, st.projects.values().flat_map(since).collect())
        })
    } else {
        (0, Vec::new())
    };
    rec("news", vec![("now", Value::U64(now)), ("tickets", list("whole", tickets))])
}

#[export(name = "ntwk:tickets/rules.start")]
fn start(name: String, members: Vec<String>) -> Value {
    string((|| {
        set_up()?;
        let mut body = format!("kind project\nname {}\n", one_line("a name", &name, MAX_NAME)?);
        for m in &members {
            a_key(m)?;
            body.push_str(&format!("member {}{}\n", ED25519, m));
        }
        // the coordinator's syncs through my nodes, so I'm in it too
        let me = my_key();
        if who_writes() != me && !members.contains(&me) {
            body.push_str(&format!("member {}{}\n", ED25519, me));
        }
        publish(signer(false), None, Vec::new(), format!("{}nonce {:016x}\n", body, random_u64()))
    })())
}

#[export(name = "ntwk:tickets/rules.add")]
fn add(project: String, key: String) -> Value {
    string(a_key(&key).and_then(|_| {
        write(&project, None, signer(false), format!("kind add\nkey {}{}\n", ED25519, key), |p| if p.now.members.contains(&key) { Err("it's a member already".to_string()) } else { Ok(()) })
    }))
}

#[export(name = "ntwk:tickets/rules.remove")]
fn remove(project: String, key: String) -> Value {
    string(write(&project, None, signer(false), format!("kind remove\nkey {}{}\n", ED25519, key), |p| {
        if !p.now.members.contains(&key) {
            return Err("it isn't a member".to_string());
        }
        if p.now.members.len() == 1 {
            return Err("it's the last member: no one could write in the project again".to_string());
        }
        Ok(())
    }))
}

#[export(name = "ntwk:tickets/rules.manager")]
fn manager(project: String, key: String) -> Value {
    let who = who_writes();
    string(a_key(&key).and_then(|_| {
        write(&project, None, signer(false), format!("kind manager\nkey {}{}\n", ED25519, key), |p| {
            if p.creator() != who {
                return Err("only the project's creator names its managers".to_string());
            }
            has(p, &key)
        })
    }))
}

#[export(name = "ntwk:tickets/rules.open")]
fn open(project: String, title: String, body: String, parent: String, as_runner: bool) -> Value {
    string((|| {
        let of = if parent.is_empty() { String::new() } else { format!("parent-ticket {}{}\n", ID, parent) };
        let owner = if as_runner { format!("owner {}{}\n", ED25519, my_key()) } else { String::new() };
        let title = one_line("a title", &title, MAX_LINE)?;
        write(&project, None, signer(as_runner), format!("kind ticket\n{}{}title {}\nnonce {:016x}\n\n{}", of, owner, title, random_u64(), body.trim()), |p| {
            if parent.is_empty() || p.now.tickets.contains_key(&parent) {
                Ok(())
            } else {
                Err("a ticket's parent is another of its project's".to_string())
            }
        })
    })())
}

#[export(name = "ntwk:tickets/rules.status")]
fn status(ticket: String, status: String, as_runner: bool) -> Value {
    string((|| {
        if !STATUSES.contains(&status.as_str()) {
            return Err(format!("a status is one of {}", STATUSES.join(", ")));
        }
        write_on(&ticket, signer(as_runner), true, "status", &format!("status {}\n", status), |_| Ok(()))
    })())
}

#[export(name = "ntwk:tickets/rules.assign")]
fn assign(ticket: String, key: String) -> Value {
    string(a_key(&key).and_then(|_| write_on(&ticket, signer(false), true, "assign", &format!("key {}{}\n", ED25519, key), |p| has(p, &key))))
}

#[export(name = "ntwk:tickets/rules.comment")]
fn comment(ticket: String, said: String, as_runner: bool) -> Value {
    string((|| {
        if said.trim().is_empty() {
            return Err("nothing to say".to_string());
        }
        write_on(&ticket, signer(as_runner), false, "comment", &format!("\n{}", said), |_| Ok(()))
    })())
}

#[export(name = "ntwk:tickets/rules.link")]
fn link(ticket: String, to: String, as_runner: bool) -> Value {
    string(one_line("a link", &to, MAX_LINE).and_then(|to| write_on(&ticket, signer(as_runner), false, "link", &format!("ref {}\n", to), |_| Ok(()))))
}

#[export(name = "ntwk:tickets/rules.plan")]
fn plan(ticket: String, targets: Vec<String>, said: String, as_runner: bool) -> Value {
    string((|| {
        if said.trim().is_empty() {
            return Err("a plan says what to do".to_string());
        }
        if targets.is_empty() {
            return Err("a plan names the repos it changes".to_string());
        }
        let mut of = String::new();
        for t in &targets {
            if !is_repo(t) {
                return Err(format!("a target is a repo's name, of at most {} letters, digits, -, _ and ., and no - first, not {}", MAX_NAME, t));
            }
            of.push_str(&format!("target {}\n", t));
        }
        write_on(&ticket, signer(as_runner), false, "plan", &format!("{}\n{}", of, said), |_| Ok(()))
    })())
}

#[export(name = "ntwk:tickets/rules.review")]
fn review(ticket: String, plan: String, verdict: String, said: String, as_runner: bool) -> Value {
    string((|| {
        if !VERDICTS.contains(&verdict.as_str()) {
            return Err(format!("a verdict is one of {}", VERDICTS.join(", ")));
        }
        if verdict != "approve" && said.trim().is_empty() {
            return Err(format!("a review that says {} says what", verdict));
        }
        write_on(&ticket, signer(as_runner), false, "plan-review", &format!("plan {}{}\nverdict {}\n\n{}", ID, plan, verdict, said), |p| {
            if p.now.tickets[&ticket].plans.contains(&plan) {
                Ok(())
            } else {
                Err("no such plan on that ticket".to_string())
            }
        })
    })())
}

#[export(name = "ntwk:tickets/rules.join")]
fn join(project: String, via: String) -> Value {
    let r = (|| {
        set_up()?;
        if !is_hex(&project) || !is_hex(&via) {
            return Err("a project and a key are 64 hex each".to_string());
        }
        STATE.with_mut(|st| {
            let p = st.projects.entry(project.clone()).or_insert_with(|| Project::new(&project));
            if !p.here() {
                p.via.insert(via);
            }
        });
        Ok(Value::Tuple(vec![]))
    })();
    answer(r, ValueType::Tuple(vec![]))
}

#[export(name = "ntwk:tickets/rules.held")]
fn held(id: String) -> bool {
    STATE.is_set() && STATE.with_mut(|st| *st.asked.entry(id).or_insert(false))
}

/// How much is here and how much the node has still to tell of, and what peers have shown since this was last
/// asked. See rules.pact
#[export(name = "ntwk:tickets/rules.heard")]
fn heard() -> Value {
    let (events, unread, listed) = if STATE.is_set() {
        STATE.with_mut(|st| (st.projects.values().map(|p| p.ids.len() as u64).sum(), st.unread.len() as u64, core::mem::take(&mut st.listed)))
    } else {
        (0, 0, Vec::new())
    };
    rec("heard", vec![("events", Value::U64(events)), ("unread", Value::U64(unread)), ("listed", strings(&listed))])
}

#[export(name = "ntwk:tickets/rules.begun")]
fn begun(scopes: Vec<String>) -> Vec<String> {
    if !STATE.is_set() {
        return Vec::new();
    }
    STATE.with(|st| scopes.into_iter().filter(|id| st.projects.get(id).is_some_and(|p| p.ids.contains(id))).collect())
}

#[export(name = "ntwk:tickets/rules.shared")]
fn shared(key: String) -> Vec<String> {
    offered(&key)
}

/// An event as ntwk-causal takes it. It waits for every parent: see rules.pact
fn given(e: &Ev) -> Value {
    let all = Value::Option { inner_type: ValueType::List(Box::new(ValueType::String)), value: None };
    rec("given", vec![("id", s(&e.id)), ("ntwk", s(&e.ntwk)), ("parents", strings(&e.parents)), ("waits-for", all)])
}

/// Of the events the node told of, the ids of all but the accepts these rules wrote, now or by a former name:
/// there may be as many as events, and they needn't be read, or taken for a project's. The node tells of what an
/// output is of first, as it was there first
fn read_of(stored: &[Value]) -> Vec<String> {
    if !STATE.with(|st| st.produces) {
        return stored.iter().map(|e| text(field(e, "id"))).collect();
    }
    let mut ids = Vec::new();
    for e in stored {
        let ntwk = text(field(e, "sm"));
        let (known, own) = STATE.with(|st| (st.told.contains(&ntwk), st.outputs.contains(&ntwk)));
        if own {
            continue;
        }
        if !known {
            // asking writes nothing
            match [RULES].iter().chain(&FORMER).map(|r| output(ntwk.clone(), r.to_string())).collect::<Result<Vec<_>, _>>() {
                Ok(of) => STATE.with_mut(|st| {
                    st.told.insert(ntwk);
                    st.outputs.extend(of);
                }),
                Err(e) => log(format!("tickets-rules: {}", e)),
            }
        }
        ids.push(text(field(e, "id")));
    }
    ids
}

#[export(name = "ntwk:tickets/rules.noted")]
fn noted(msg: Vec<u8>) -> Value {
    let noted = |events: Vec<Value>, policy: bool, failed: Option<String>| {
        let failed = Value::Option { inner_type: ValueType::String, value: failed.map(|e| Box::new(Value::String(e))) };
        rec("noted", vec![("events", list("stored-event", events)), ("policy", Value::Bool(policy)), ("failed", failed)])
    };
    let answer = |events, policy| noted(events, policy, None);
    let unread = |why: String| noted(Vec::new(), false, Some(why));
    if !STATE.is_set() {
        return answer(Vec::new(), false);
    }
    // ntwk-client answers none for a message that isn't the node's, and for one whose events it couldn't ask for
    let told = msg.starts_with(b"ntwk-stored ");
    let Value::Option { value: Some(n), .. } = notification(msg) else {
        return if told { unread("the node didn't say what it stored".to_string()) } else { answer(Vec::new(), false) };
    };
    let stored = items(field(&n, "stored").unwrap_or(&Value::Bool(false)));
    // also the ones that aren't read below. If the others can't be, these rules end
    let told: BTreeSet<String> = stored.iter().map(|e| bare(ID, &text(field(e, "id"))).to_string()).collect();
    STATE.with_mut(|st| st.unread.retain(|id| !told.contains(id)));
    let ids = read_of(stored);
    if ids.is_empty() {
        return answer(Vec::new(), false);
    }
    let got = match ok(node_events(ids)) {
        Ok(got) => got,
        Err(e) => return unread(e),
    };
    let mut stored = Vec::new();
    let mut of: BTreeMap<String, Vec<Ev>> = BTreeMap::new();
    for ev in items(&got).iter().map(read) {
        stored.push(rec("stored-event", vec![("id", s(&ev.id)), ("scopes", strings(&[ev.ntwk.clone()]))]));
        of.entry(ev.ntwk.clone()).or_default().push(ev);
    }
    let mut policy = false;
    for (project, evs) in of {
        let new = causal_take(project.clone(), list("given", evs.iter().map(given).collect()));
        let (changed, accepts) = STATE.with_mut(|st| {
            let p = st.projects.entry(project.clone()).or_insert_with(|| Project::new(&project));
            let before = (p.here(), p.now.members.clone());
            for ev in evs {
                p.ids.insert(ev.id.clone());
                p.events.entry(ev.id.clone()).or_insert(ev);
            }
            st.count += 1;
            let mut accepts = Vec::new();
            for place in items(&new) {
                let id = text(field(place, "id"));
                p.deliver(&id);
                accepts.extend(p.accept(&id));
                p.touch(&id, st.count);
            }
            p.settle();
            if p.here() {
                p.via.clear();
            }
            (before != (p.here(), p.now.members.clone()), accepts)
        });
        policy |= changed;
        if !accepts.is_empty() && STATE.with(|st| st.produces) {
            // what the node couldn't take goes with the next ones, or at the next start
            if let Err(e) = write_accepts(format!("{}{}", ID, project), RULES.to_string(), list("accepted", accepts)) {
                log(format!("tickets-rules: writing what counts of {}: {}", &project[..12], e));
            }
        }
    }
    answer(stored, policy)
}

// ── ntwk:sync/app: a project syncs with its members' nodes ──────────────────

#[export(name = "ntwk:sync/app.key")]
fn app_key() -> String {
    my_key()
}

#[export(name = "ntwk:sync/app.sign")]
fn app_sign(data: Vec<u8>) -> Result<Vec<u8>, String> {
    let sig = key_sign(KEY.to_string(), data)?;
    unhex(&sig).filter(|b| b.len() == 64).ok_or_else(|| "sign: not 64 bytes".to_string())
}

#[export(name = "ntwk:sync/app.nonce")]
fn app_nonce() -> String {
    format!("{:016x}{:016x}", random_u64(), random_u64())
}

#[export(name = "ntwk:sync/app.knows")]
fn app_knows(key: String) -> bool {
    STATE.is_set() && STATE.with(|st| key == st.me || st.projects.values().any(|p| p.syncs(&key, &st.me)))
}

fn offered(key: &str) -> Vec<String> {
    if !STATE.is_set() {
        return Vec::new();
    }
    STATE.with(|st| st.projects.iter().filter(|(_, p)| p.syncs(key, &st.me)).map(|(id, _)| id.clone()).collect())
}

#[export(name = "ntwk:sync/app.offer")]
fn app_offer(key: String) -> Vec<String> {
    offered(&key)
}

#[export(name = "ntwk:sync/app.take-up")]
fn app_take_up(key: String, scope: String) -> bool {
    // another node of mine has a project: so do I
    STATE.is_set()
        && is_hex(&scope)
        && STATE.with_mut(|st| {
            if key != st.me {
                return false;
            }
            st.projects.entry(scope.clone()).or_insert_with(|| Project::new(&scope)).taken = true;
            true
        })
}

fn under<'a>(ids: &'a BTreeSet<String>, prefix: &str) -> Vec<&'a String> {
    ids.range(prefix.to_string()..).take_while(|i| i.starts_with(prefix)).collect()
}

#[export(name = "ntwk:sync/app.ids")]
fn app_ids(scope: String, prefix: String) -> Vec<String> {
    if !STATE.is_set() {
        return Vec::new();
    }
    STATE.with_mut(|st| {
        // listing one event by its whole id: what a peer that holds it said so for (see held)
        if let Some(held) = st.asked.get_mut(&prefix) {
            *held = true;
        }
        if (ASKED_FROM..64).contains(&prefix.len()) && scope.starts_with(&prefix) {
            st.listed.push(prefix.clone());
        }
    });
    STATE.with(|st| st.projects.get(&scope).map(|p| under(&p.ids, &prefix).into_iter().cloned().collect()).unwrap_or_default())
}

/// The sum mod 2^256 of ids, as 64 hex
fn sum(ids: &[&String]) -> String {
    let mut acc = [0u64; 4];
    for id in ids {
        let mut carry = 0u128;
        for limb in (0..4).rev() {
            let part = id.get(limb * 16..limb * 16 + 16).and_then(|p| u64::from_str_radix(p, 16).ok()).unwrap_or(0);
            let t = acc[limb] as u128 + part as u128 + carry;
            acc[limb] = t as u64;
            carry = t >> 64;
        }
    }
    acc.iter().map(|l| format!("{:016x}", l)).collect()
}

#[export(name = "ntwk:sync/app.fingerprints")]
fn app_fingerprints(scope: String, prefixes: Vec<String>) -> Value {
    let empty = BTreeSet::new();
    let items = if !STATE.is_set() {
        Vec::new()
    } else {
        STATE.with(|st| {
            let ids = st.projects.get(&scope).map(|p| &p.ids).unwrap_or(&empty);
            prefixes
                .iter()
                .map(|p| {
                    let these = under(ids, p);
                    rec("fingerprint", vec![("sum", s(&sum(&these))), ("count", Value::U64(these.len() as u64))])
                })
                .collect()
        })
    };
    list("fingerprint", items)
}

#[export(name = "ntwk:sync/app.in-scopes")]
fn app_in_scopes(scopes: Vec<String>, ids: Vec<String>) -> Vec<String> {
    if !STATE.is_set() {
        return Vec::new();
    }
    STATE.with(|st| ids.into_iter().filter(|i| scopes.iter().any(|sc| st.projects.get(sc).map_or(false, |p| p.ids.contains(i)))).collect())
}

#[export(name = "ntwk:sync/app.scopes-of")]
fn app_scopes_of(t: Vec<u8>) -> Vec<String> {
    match ok(read_event(t)) {
        Ok(e) => vec![read(&e).ntwk],
        Err(_) => Vec::new(),
    }
}

#[export(name = "ntwk:sync/app.get")]
fn app_get(ids: Vec<String>) -> Value {
    let mut files = ok(node_files(named(ids))).unwrap_or_else(|_| list("event-file", Vec::new()));
    // named as the protocol asked for them
    if let Value::List { items, .. } = &mut files {
        for (n, v) in items.iter_mut().filter_map(|f| if let Value::Record { fields, .. } = f { Some(fields) } else { None }).flatten() {
            if n == "id" {
                *v = s(bare(ID, &text(Some(v))));
            }
        }
    }
    files
}

#[export(name = "ntwk:sync/app.admit")]
fn app_admit(file: Vec<u8>) -> Result<String, String> {
    let id = bare(ID, &node_admit(file)?).to_string();
    STATE.with_mut(|st| {
        // the node will tell of it: also of one it had already, if these rules are still reading its store
        if !st.projects.values().any(|p| p.ids.contains(&id)) {
            st.unread.insert(id.clone());
        }
    });
    Ok(id)
}
