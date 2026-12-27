//! The rules of projects and tickets, as a packr package: see rules.pact for the events, their
//! order, and who may write each.
//!
//! It keeps every event this node holds, by scope (its project), and each machine's as a graph: the
//! ones placed (all their parents here) by depth then id, and the ones waiting on a parent, so
//! events may arrive in any order. It learns of events from the node's watch only (the tickets core
//! passes each notification to `noted`), so an event this node writes counts when the node has
//! stored it, like any other.

#![no_std]

extern crate alloc;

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
#[import(module = "ntwk:client/events", name = "read")]
fn read_event(text: Vec<u8>) -> Value;
#[import(module = "ntwk:client/events", name = "notification")]
fn notification(message: Vec<u8>) -> Value;

/// The key I write with, and my nodes prove themselves with
const KEY: &str = "ntwk-me";
/// A runner's own key: what it signs for its agents with
const RUNNER_KEY: &str = "ntwk-runner";
/// The key of the agent that coordinates the others for me: what it signs with
const COORDINATOR_KEY: &str = "ntwk-coordinator";
/// The most parents an event names
const MAX_PARENTS: usize = 16;
const STATUSES: [&str; 4] = ["open", "in-progress", "done", "closed"];
/// The longest name, title or ref, in bytes
const MAX_NAME: usize = 64;
const MAX_LINE: usize = 1024;

// ── state ───────────────────────────────────────────────────────────────────

struct Ev {
    id: String,
    /// its machine: a project or a ticket
    sm: String,
    author: String,
    kind: String,
    /// its head's lines, by their first word: the first of each
    fields: BTreeMap<String, String>,
    /// a project's genesis: the members it names
    members: Vec<String>,
    /// what follows its head
    rest: String,
    parents: Vec<String>,
    /// once placed
    depth: Option<u32>,
    /// once placed: its author might write it, and it makes sense
    valid: bool,
}

impl Ev {
    fn get(&self, name: &str) -> &str {
        self.fields.get(name).map_or("", |v| v)
    }

    /// The scope it syncs in: its project. From the event alone, so every node puts it in the same
    /// one, whatever else has arrived. None: not an event of these rules
    fn scope(&self) -> Option<String> {
        match self.kind.as_str() {
            "project" | "add" | "remove" => Some(self.sm.clone()),
            "ticket" | "status" | "assign" | "comment" | "link" if is_id(self.get("project")) => Some(self.get("project").to_string()),
            _ => None,
        }
    }
}

/// A state machine's events, as a graph
struct Machine {
    id: String,
    events: BTreeMap<String, Ev>,
    /// placed, in order
    order: BTreeSet<(u32, String)>,
    /// a parent not placed yet, and the events waiting on it
    waiting: BTreeMap<String, Vec<String>>,
    /// the placed events nothing placed follows
    heads: BTreeSet<String>,
}

impl Machine {
    fn new(id: &str) -> Self {
        Machine { id: id.to_string(), events: BTreeMap::new(), order: BTreeSet::new(), waiting: BTreeMap::new(), heads: BTreeSet::new() }
    }

    fn placed(&self, id: &str) -> Option<u32> {
        self.events.get(id).and_then(|e| e.depth)
    }

    /// Its genesis, once here, if it's one of this kind
    fn genesis(&self, kind: &str) -> Option<&Ev> {
        self.events.get(&self.id).filter(|e| e.valid && e.kind == kind)
    }

    /// Take an event in, and place it and whatever waited on it, if its parents are here. `ever`:
    /// who's been a member of its project, as far as is known here (see judge_again)
    fn take(&mut self, mut ev: Ev, ever: &BTreeSet<String>) {
        if self.events.contains_key(&ev.id) {
            return;
        }
        let id = ev.id.clone();
        // everything follows the genesis, also what doesn't say so
        if ev.parents.is_empty() && id != self.id {
            ev.parents.push(self.id.clone());
        }
        self.events.insert(id.clone(), ev);
        let mut todo = vec![id];
        while let Some(id) = todo.pop() {
            if self.placed(&id).is_some() {
                continue;
            }
            let parents = self.events[&id].parents.clone();
            let missing: Vec<&String> = parents.iter().filter(|p| self.placed(p).is_none()).collect();
            if !missing.is_empty() {
                for p in missing {
                    let w = self.waiting.entry(p.clone()).or_default();
                    if !w.contains(&id) {
                        w.push(id.clone());
                    }
                }
                continue;
            }
            let depth = parents.iter().filter_map(|p| self.placed(p)).max().map_or(0, |d| d + 1);
            let valid = self.judge(&id, ever);
            let e = self.events.get_mut(&id).unwrap();
            e.depth = Some(depth);
            e.valid = valid;
            for p in &parents {
                self.heads.remove(p);
            }
            self.heads.insert(id.clone());
            self.order.insert((depth, id.clone()));
            if let Some(next) = self.waiting.remove(&id) {
                todo.extend(next);
            }
        }
    }

    /// Judge a ticket's events again, now that these keys too have been members of its project: its
    /// events may come before the one that made someone a member. So what counts depends on which
    /// events are here, and not on the order they came in
    fn judge_again(&mut self, new: &BTreeSet<String>, ever: &BTreeSet<String>) {
        // only an assign asks who's a member, and what follows it asks who it was given to
        if !self.order.iter().any(|(_, id)| self.events[id].kind == "assign" && new.contains(self.events[id].get("key"))) {
            return;
        }
        // in order, so what an event follows is judged before it
        let order: Vec<String> = self.order.iter().map(|(_, id)| id.clone()).collect();
        for id in order {
            let valid = self.judge(&id, ever);
            self.events.get_mut(&id).unwrap().valid = valid;
        }
    }

    /// Whether an event counts, by what its author had seen: all of that is placed and judged
    fn judge(&self, id: &str, ever: &BTreeSet<String>) -> bool {
        let e = &self.events[id];
        // the node has checked its signature, so it has one: but nothing below is to rest on that
        if !is_id(&e.author) {
            return false;
        }
        if e.id == self.id {
            return match e.kind.as_str() {
                "project" => !e.get("name").is_empty(),
                "ticket" => !e.get("title").is_empty(),
                _ => false,
            };
        }
        let past = self.past(&e.parents);
        match e.kind.as_str() {
            "add" | "remove" => is_id(e.get("key")) && self.members(past.as_ref()).contains(&e.author),
            // a ticket's events are its project's: one that names another synced with that one
            _ if self.genesis("ticket").map_or(true, |g| g.get("project") != e.get("project")) => false,
            "status" => STATUSES.contains(&e.get("status")) && self.runs(&e.author, past.as_ref()),
            // to someone who was ever a member: the ticket's events don't follow the project's, so
            // whether they were one just then isn't something every node could agree on
            "assign" => ever.contains(e.get("key")) && self.runs(&e.author, past.as_ref()),
            "comment" => !e.rest.trim().is_empty(),
            "link" => !e.get("ref").is_empty(),
            _ => false,
        }
    }

    /// The placed events these are, or follow. None: that's all of them
    fn past(&self, parents: &[String]) -> Option<BTreeSet<String>> {
        if self.heads.iter().all(|h| parents.contains(h)) {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut todo = parents.to_vec();
        while let Some(id) = todo.pop() {
            if let Some(e) = self.events.get(&id) {
                if seen.insert(id) {
                    todo.extend(e.parents.iter().cloned());
                }
            }
        }
        Some(seen)
    }

    /// The events that count, in order: all, or the ones in a past
    fn valid<'a>(&'a self, past: Option<&'a BTreeSet<String>>) -> impl DoubleEndedIterator<Item = &'a Ev> {
        self.order.iter().filter(move |(_, id)| past.map_or(true, |p| p.contains(id))).map(|(_, id)| &self.events[id]).filter(|e| e.valid)
    }

    // a project's

    /// Its members, now or as of a past
    fn members(&self, past: Option<&BTreeSet<String>>) -> BTreeSet<String> {
        let mut members = BTreeSet::new();
        for e in self.valid(past) {
            match e.kind.as_str() {
                "project" => members.extend(self.named(e)),
                "add" => {
                    members.insert(e.get("key").to_string());
                }
                "remove" => {
                    members.remove(e.get("key"));
                }
                _ => {}
            }
        }
        members
    }

    /// Everyone who's been a member
    fn ever(&self) -> BTreeSet<String> {
        let mut ever = BTreeSet::new();
        for e in self.valid(None) {
            match e.kind.as_str() {
                "project" => ever.extend(self.named(e)),
                "add" => {
                    ever.insert(e.get("key").to_string());
                }
                _ => {}
            }
        }
        ever
    }

    /// The members a project's genesis names, and its author
    fn named(&self, genesis: &Ev) -> Vec<String> {
        let mut m: Vec<String> = genesis.members.iter().filter(|k| is_id(k)).cloned().collect();
        m.push(genesis.author.clone());
        m
    }

    // a ticket's

    /// Who's to do it, now or as of a past. None: no one yet
    fn assignee<'a>(&'a self, past: Option<&'a BTreeSet<String>>) -> Option<&'a str> {
        self.valid(past).rev().find(|e| e.kind == "assign").map(|e| e.get("key"))
    }

    fn status(&self) -> &str {
        self.valid(None).rev().find(|e| e.kind == "status").map_or("open", |e| e.get("status"))
    }

    /// Whether this key may set its status and assignee: its reporter, its owner, or its assignee
    fn runs(&self, key: &str, past: Option<&BTreeSet<String>>) -> bool {
        self.events.get(&self.id).map_or(false, |g| g.author == key || g.get("owner") == key) || self.assignee(past) == Some(key)
    }
}

/// What syncs together: a project, and its tickets
struct Scope {
    /// every event of it this node holds, placed or not: what syncs
    ids: BTreeSet<String>,
    project: Machine,
    tickets: BTreeMap<String, Machine>,
    members: BTreeSet<String>,
    /// everyone who's been a member
    ever: BTreeSet<String>,
    /// the keys it's being joined through, until its genesis arrives
    via: BTreeSet<String>,
    /// another node of mine has it
    taken: bool,
}

impl Scope {
    fn new(id: &str) -> Self {
        Scope {
            ids: BTreeSet::new(),
            project: Machine::new(id),
            tickets: BTreeMap::new(),
            members: BTreeSet::new(),
            ever: BTreeSet::new(),
            via: BTreeSet::new(),
            taken: false,
        }
    }

    fn genesis(&self) -> Option<&Ev> {
        self.project.genesis("project")
    }

    fn here(&self) -> bool {
        self.genesis().is_some()
    }

    /// Whether it syncs with a peer that has this key. One being joined does only with who it's
    /// joined through: my other nodes needn't wait for a project that may never come
    fn syncs(&self, key: &str, me: &str) -> bool {
        if self.here() {
            key == me || self.members.contains(key)
        } else {
            self.via.contains(key) || (self.taken && key == me)
        }
    }

    /// A ticket, if it's whole and a member's
    fn shown<'a>(&self, t: &'a Machine) -> Option<&'a Ev> {
        t.genesis("ticket").filter(|g| self.here() && self.ever.contains(&g.author))
    }

    /// A ticket's changes that count, in order
    fn changes<'a>(&'a self, t: &'a Machine) -> impl Iterator<Item = &'a Ev> {
        t.valid(None).filter(|e| match e.kind.as_str() {
            "status" | "assign" => true,
            "comment" | "link" => self.ever.contains(&e.author),
            _ => false,
        })
    }
}

struct State {
    /// my key: my nodes know each other by it, whoever signs
    me: String,
    /// the coordinator's key, if everything written here is signed with that
    coordinator: Option<String>,
    /// by the project's id. Of a project whose genesis isn't here yet too: its events may be
    /// stored before it, and are kept until it comes
    scopes: BTreeMap<String, Scope>,
    /// events of mine asked about, and whether a peer has shown it holds them
    asked: BTreeMap<String, bool>,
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
    v.map(|l| items(l).iter().filter_map(|x| if let Value::U8(b) = x { Some(*b) } else { None }).collect()).unwrap_or_default()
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

fn is_id(x: &str) -> bool {
    x.len() == 64 && x.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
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
    if is_id(x) {
        Ok(())
    } else {
        Err(format!("a key is 64 hex, not {}", x))
    }
}

/// An event as ntwk-client read it, as these rules see it
fn read(e: &Value) -> Ev {
    let body = as_bytes(field(e, "body"));
    let body = String::from_utf8_lossy(&body);
    let (head, rest) = body.split_once("\n\n").unwrap_or((&body, ""));
    let (mut fields, mut members) = (BTreeMap::new(), Vec::new());
    for line in head.lines() {
        if let Some((k, v)) = line.split_once(' ') {
            if k == "member" {
                members.push(v.to_string());
            }
            fields.entry(k.to_string()).or_insert_with(|| v.to_string());
        }
    }
    Ev {
        id: text(field(e, "id")),
        sm: text(field(e, "sm")),
        author: text(field(e, "author")),
        kind: fields.get("kind").cloned().unwrap_or_default(),
        fields,
        members,
        rest: rest.to_string(),
        parents: texts(field(e, "parents")),
        depth: None,
        valid: false,
    }
}

fn project_value(sc: &Scope) -> Value {
    let g = sc.genesis();
    let members: Vec<String> = sc.members.iter().cloned().collect();
    rec(
        "project",
        vec![
            ("id", s(&sc.project.id)),
            ("name", s(g.map_or("", |g| g.get("name")))),
            ("author", s(g.map_or("", |g| &g.author))),
            ("members", strings(&members)),
            ("tickets", Value::U32(sc.tickets.values().filter(|t| sc.shown(t).is_some()).count() as u32)),
            ("here", Value::Bool(g.is_some())),
        ],
    )
}

fn ticket_value(sc: &Scope, t: &Machine, g: &Ev) -> Value {
    let count = |kind: &str| Value::U32(sc.changes(t).filter(|e| e.kind == kind).count() as u32);
    rec(
        "ticket",
        vec![
            ("id", s(&t.id)),
            ("project", s(&sc.project.id)),
            ("parent", s(Some(g.get("parent")).filter(|p| is_id(p)).unwrap_or(""))),
            ("title", s(g.get("title"))),
            ("body", s(&g.rest)),
            ("reporter", s(&g.author)),
            ("owner", s(Some(g.get("owner")).filter(|k| is_id(k)).unwrap_or(""))),
            ("assignee", s(t.assignee(None).unwrap_or(""))),
            ("status", s(t.status())),
            ("comments", count("comment")),
            ("links", count("link")),
        ],
    )
}

fn change_value(e: &Ev) -> Value {
    let said = match e.kind.as_str() {
        "status" => e.get("status"),
        "assign" => e.get("key"),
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
            ("parents", strings(&e.parents)),
            ("depth", Value::U32(e.depth.unwrap_or(0))),
        ],
    )
}

fn publish(key: &str, sm: Option<&str>, parents: Vec<String>, body: String) -> Result<String, String> {
    let sm = Value::Option { inner_type: ValueType::String, value: sm.map(|x| Box::new(s(x))) };
    node_publish(key.to_string(), sm, parents, body.into_bytes())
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

fn heads(m: &Machine) -> Vec<String> {
    m.heads.iter().take(MAX_PARENTS).cloned().collect()
}

/// Of a project this key (mine, my coordinator's or my runner's) may write in
fn in_project<T>(project: &str, who: &str, f: impl FnOnce(&State, &Scope) -> Result<T, String>) -> Result<T, String> {
    set_up()?;
    STATE.with(|st| {
        let sc = st.scopes.get(project).filter(|sc| sc.here()).ok_or("no such project")?;
        if !sc.members.contains(who) {
            let name = sc.genesis().map_or("", |g| g.get("name"));
            return Err(if who == st.me {
                format!("you aren't a member of {}", name)
            } else {
                let whose = if st.coordinator.as_deref() == Some(who) { "coordinator" } else { "runner" };
                format!("the {} isn't a member of {}: `ntwk-tickets project add {} {}` adds it", whose, name, &project[..12], who)
            });
        }
        f(st, sc)
    })
}

/// Of a ticket whose project this key may write in: with `runs`, only as its reporter, its owner or its assignee
fn in_ticket<T>(ticket: &str, who: &str, runs: bool, f: impl FnOnce(&State, &Scope, &Machine) -> Result<T, String>) -> Result<T, String> {
    set_up()?;
    let project = STATE.with(|st| st.scopes.iter().find(|(_, sc)| sc.tickets.get(ticket).map_or(false, |t| sc.shown(t).is_some())).map(|(p, _)| p.clone())).ok_or("no such ticket")?;
    in_project(&project, who, |st, sc| {
        let t = &sc.tickets[ticket];
        // as every node will judge it: by the parents it's going to have
        if runs && !t.runs(who, t.past(&heads(t)).as_ref()) {
            return Err("only its reporter, its owner and its assignee may do that".to_string());
        }
        f(st, sc, t)
    })
}

/// Who writes with one of my keys
fn public(key: &str) -> Result<String, String> {
    if key == KEY {
        Ok(my_key())
    } else {
        node_key(key.to_string())
    }
}

/// Write an event of a ticket
fn write(ticket: &str, key: &str, runs: bool, kind: &str, rest: &str) -> Result<String, String> {
    let who = public(key)?;
    let (project, parents) = in_ticket(ticket, &who, runs, |_, sc, t| Ok((sc.project.id.clone(), heads(t))))?;
    publish(key, Some(ticket), parents, format!("kind {}\nproject {}\n{}", kind, project, rest))
}

// ── ntwk:tickets/rules ──────────────────────────────────────────────────────

#[export(name = "ntwk:tickets/rules.setup")]
fn setup(node: String, watcher: String) -> Value {
    string((|| {
        node_use(node)?;
        let me = node_key(KEY.to_string())?;
        STATE.set(State { me: me.clone(), coordinator: None, scopes: BTreeMap::new(), asked: BTreeMap::new() });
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
        let key = node_key(COORDINATOR_KEY.to_string())?;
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
        STATE.with(|st| st.scopes.values().filter(|sc| sc.here() || sc.taken || !sc.via.is_empty()).map(project_value).collect())
    } else {
        Vec::new()
    };
    list("project", items)
}

#[export(name = "ntwk:tickets/rules.tickets")]
fn tickets() -> Value {
    let items = if STATE.is_set() {
        STATE.with(|st| st.scopes.values().flat_map(|sc| sc.tickets.values().filter_map(move |t| sc.shown(t).map(|g| ticket_value(sc, t, g)))).collect())
    } else {
        Vec::new()
    };
    list("ticket", items)
}

#[export(name = "ntwk:tickets/rules.changes")]
fn changes(ticket: String) -> Value {
    let r = set_up().and_then(|_| {
        STATE.with(|st| {
            let (sc, t) = st.scopes.values().find_map(|sc| sc.tickets.get(&ticket).filter(|t| sc.shown(t).is_some()).map(|t| (sc, t))).ok_or("no such ticket")?;
            Ok(list("change", sc.changes(t).map(change_value).collect()))
        })
    });
    answer(r, ValueType::List(Box::new(ValueType::Record("change".to_string()))))
}

#[export(name = "ntwk:tickets/rules.start")]
fn start(name: String, members: Vec<String>) -> Value {
    string((|| {
        set_up()?;
        let mut body = format!("kind project\nname {}\n", one_line("a name", &name, MAX_NAME)?);
        for m in &members {
            a_key(m)?;
            body.push_str(&format!("member {}\n", m));
        }
        // the coordinator's syncs through my nodes, so I'm in it too
        let me = my_key();
        if who_writes() != me && !members.contains(&me) {
            body.push_str(&format!("member {}\n", me));
        }
        publish(signer(false), None, Vec::new(), format!("{}nonce {:016x}\n", body, random_u64()))
    })())
}

#[export(name = "ntwk:tickets/rules.add")]
fn add(project: String, key: String) -> Value {
    string((|| {
        a_key(&key)?;
        let parents = in_project(&project, &who_writes(), |_, sc| if sc.members.contains(&key) { Err("it's a member already".to_string()) } else { Ok(heads(&sc.project)) })?;
        publish(signer(false), Some(&project), parents, format!("kind add\nkey {}\n", key))
    })())
}

#[export(name = "ntwk:tickets/rules.remove")]
fn remove(project: String, key: String) -> Value {
    string((|| {
        let parents = in_project(&project, &who_writes(), |_, sc| {
            if !sc.members.contains(&key) {
                return Err("it isn't a member".to_string());
            }
            if sc.members.len() == 1 {
                return Err("it's the last member: no one could write in the project again".to_string());
            }
            Ok(heads(&sc.project))
        })?;
        publish(signer(false), Some(&project), parents, format!("kind remove\nkey {}\n", key))
    })())
}

#[export(name = "ntwk:tickets/rules.open")]
fn open(project: String, title: String, body: String, parent: String, as_runner: bool) -> Value {
    string((|| {
        let key = signer(as_runner);
        in_project(&project, &public(key)?, |_, sc| {
            if parent.is_empty() || sc.tickets.get(&parent).map_or(false, |t| sc.shown(t).is_some()) {
                Ok(())
            } else {
                Err("a ticket's parent is another of its project's".to_string())
            }
        })?;
        let parent = if parent.is_empty() { String::new() } else { format!("parent {}\n", parent) };
        // a runner sets no status or assignee, so someone has to be able to
        let owner = if as_runner { format!("owner {}\n", my_key()) } else { String::new() };
        let title = one_line("a title", &title, MAX_LINE)?;
        publish(key, None, Vec::new(), format!("kind ticket\nproject {}\n{}{}title {}\nnonce {:016x}\n\n{}", project, parent, owner, title, random_u64(), body.trim()))
    })())
}

#[export(name = "ntwk:tickets/rules.status")]
fn status(ticket: String, status: String) -> Value {
    string((|| {
        if !STATUSES.contains(&status.as_str()) {
            return Err(format!("a status is one of {}", STATUSES.join(", ")));
        }
        write(&ticket, signer(false), true, "status", &format!("status {}\n", status))
    })())
}

#[export(name = "ntwk:tickets/rules.assign")]
fn assign(ticket: String, key: String) -> Value {
    string((|| {
        a_key(&key)?;
        // its node wouldn't get the ticket
        in_ticket(&ticket, &who_writes(), true, |_, sc, _| if sc.members.contains(&key) { Ok(()) } else { Err(format!("{} isn't a member of its project: add it first", &key[..8])) })?;
        write(&ticket, signer(false), true, "assign", &format!("key {}\n", key))
    })())
}

#[export(name = "ntwk:tickets/rules.comment")]
fn comment(ticket: String, said: String, as_runner: bool) -> Value {
    string((|| {
        if said.trim().is_empty() {
            return Err("nothing to say".to_string());
        }
        write(&ticket, signer(as_runner), false, "comment", &format!("\n{}", said))
    })())
}

#[export(name = "ntwk:tickets/rules.link")]
fn link(ticket: String, to: String, as_runner: bool) -> Value {
    string(one_line("a link", &to, MAX_LINE).and_then(|to| write(&ticket, signer(as_runner), false, "link", &format!("ref {}\n", to))))
}

#[export(name = "ntwk:tickets/rules.join")]
fn join(project: String, via: String) -> Value {
    let r = (|| {
        set_up()?;
        if !is_id(&project) || !is_id(&via) {
            return Err("a project and a key are 64 hex each".to_string());
        }
        STATE.with_mut(|st| {
            let sc = st.scopes.entry(project.clone()).or_insert_with(|| Scope::new(&project));
            if !sc.here() {
                sc.via.insert(via);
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

#[export(name = "ntwk:tickets/rules.shared")]
fn shared(key: String) -> Vec<String> {
    offered(&key)
}

#[export(name = "ntwk:tickets/rules.noted")]
fn noted(msg: Vec<u8>) -> Value {
    let answer = |events: Vec<Value>, policy: bool| rec("noted", vec![("events", list("stored-event", events)), ("policy", Value::Bool(policy))]);
    if !STATE.is_set() {
        return answer(Vec::new(), false);
    }
    let Value::Option { value: Some(n), .. } = notification(msg) else { return answer(Vec::new(), false) };
    let ids: Vec<String> = items(field(&n, "stored").unwrap_or(&Value::Bool(false))).iter().map(|e| text(field(e, "id"))).collect();
    if ids.is_empty() {
        return answer(Vec::new(), false);
    }
    let Ok(got) = ok(node_events(ids)) else { return answer(Vec::new(), false) };
    let (mut events, mut policy) = (Vec::new(), false);
    STATE.with_mut(|st| {
        for ev in items(&got).iter().map(read) {
            let Some(scope) = ev.scope() else { continue };
            events.push(rec("stored-event", vec![("id", s(&ev.id)), ("scopes", strings(&[scope.clone()]))]));
            let sc = st.scopes.entry(scope.clone()).or_insert_with(|| Scope::new(&scope));
            sc.ids.insert(ev.id.clone());
            let of_project = matches!(ev.kind.as_str(), "project" | "add" | "remove");
            if !of_project {
                let sm = ev.sm.clone();
                sc.tickets.entry(sm.clone()).or_insert_with(|| Machine::new(&sm)).take(ev, &sc.ever);
                continue;
            }
            let was_here = sc.here();
            sc.project.take(ev, &sc.ever);
            if !sc.here() {
                continue;
            }
            let members = sc.project.members(None);
            policy |= !was_here || members != sc.members;
            sc.members = members;
            let ever = sc.project.ever();
            let new: BTreeSet<String> = ever.difference(&sc.ever).cloned().collect();
            if !new.is_empty() {
                for t in sc.tickets.values_mut() {
                    t.judge_again(&new, &ever);
                }
            }
            sc.ever = ever;
            sc.via.clear();
        }
    });
    answer(events, policy)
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
    STATE.is_set() && STATE.with(|st| key == st.me || st.scopes.values().any(|sc| sc.syncs(&key, &st.me)))
}

fn offered(key: &str) -> Vec<String> {
    if !STATE.is_set() {
        return Vec::new();
    }
    STATE.with(|st| st.scopes.iter().filter(|(_, sc)| sc.syncs(key, &st.me)).map(|(id, _)| id.clone()).collect())
}

#[export(name = "ntwk:sync/app.offer")]
fn app_offer(key: String) -> Vec<String> {
    offered(&key)
}

#[export(name = "ntwk:sync/app.take-up")]
fn app_take_up(key: String, scope: String) -> bool {
    // another node of mine has a project: so do I
    STATE.is_set()
        && is_id(&scope)
        && STATE.with_mut(|st| {
            if key != st.me {
                return false;
            }
            st.scopes.entry(scope.clone()).or_insert_with(|| Scope::new(&scope)).taken = true;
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
    });
    STATE.with(|st| st.scopes.get(&scope).map(|sc| under(&sc.ids, &prefix).into_iter().cloned().collect()).unwrap_or_default())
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
            let ids = st.scopes.get(&scope).map(|sc| &sc.ids).unwrap_or(&empty);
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
    STATE.with(|st| ids.into_iter().filter(|i| scopes.iter().any(|sc| st.scopes.get(sc).map_or(false, |s| s.ids.contains(i)))).collect())
}

#[export(name = "ntwk:sync/app.scopes-of")]
fn app_scopes_of(t: Vec<u8>) -> Vec<String> {
    match ok(read_event(t)) {
        Ok(e) => read(&e).scope().into_iter().collect(),
        Err(_) => Vec::new(),
    }
}

#[export(name = "ntwk:sync/app.get")]
fn app_get(ids: Vec<String>) -> Value {
    ok(node_files(ids)).unwrap_or_else(|_| list("event-file", Vec::new()))
}

#[export(name = "ntwk:sync/app.admit")]
fn app_admit(file: Vec<u8>) -> Result<String, String> {
    node_admit(file)
}
