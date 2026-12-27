//! `migrate`: moves the tickets of a store from before projects were ntwks (`ntwk 1`, a state machine
//! per ticket) to this format (rules/rules.pact), each event signed again by the key that signed it.
//!
//! **What a new event is follows from the old one and its past**, and from nothing else: not from which
//! others are in the store, or where it's done. So every machine works out the same ids for the same
//! events, also of ones it can't sign. It writes the ones whose keys it has, and the rest come from the
//! machines that have theirs, which wrote them with these ids too.
//!
//! - Only what counted, by the rules there were then, is moved: what didn't could count by the new ones.
//! - An event follows what it did. A project's and its tickets' events didn't follow each other, and now
//!   its author has to have seen that they're a member. So it also follows the event that made them one
//!   (and an assign, the one that made its assignee one), where it doesn't descend from it already. It
//!   doesn't follow any other: what order those were in was never written down.
//! - A ticket keeps its old id on a line of its own, `was`.
//!
//! Nothing is written before the rules themselves have read all of it, signed here or not, in a folder of
//! its own, and made the same projects and tickets of it as there were.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use ntwk_event::{encode, hex_of_id, hex_of_key, id_from_hex, id_of, key_bytes, key_from_hex, to_sign};

use crate::{App, Options, Signs, STATUSES, UNLISTED};

/// The keys an event may be signed again with
const KEYS: [&str; 3] = ["ntwk-me", "ntwk-runner", "ntwk-coordinator"];
/// How long what the rules make of it may stay the same, and wrong, before that's their answer
const SETTLED: Duration = Duration::from_secs(5);

type Files = BTreeMap<String, Vec<u8>>;

// ── the old stores ──────────────────────────────────────────────────────────

/// An event of the old format. Ids and keys are bare hex
struct Old {
    id: String,
    /// its project or ticket
    sm: String,
    author: String,
    parents: Vec<String>,
    kind: String,
    head: String,
    rest: String,
}

impl Old {
    fn get(&self, name: &str) -> &str {
        self.head.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(' ')).unwrap_or("")
    }

    fn genesis(&self) -> bool {
        self.sm == self.id
    }
}

fn is_hex(x: &str) -> bool {
    hex_of_id(&id_from_hex(x)).is_some()
}

fn signed_by(author: &str, said: &[u8], sig: &[u8]) -> bool {
    let key = key_bytes(&key_from_hex(author)).and_then(|k| VerifyingKey::from_bytes(&k).ok());
    key.zip(Signature::from_slice(sig).ok()).is_some_and(|(k, sig)| k.verify_strict(said, &sig).is_ok())
}

fn read_old(id: &str, file: &[u8]) -> Result<Old, String> {
    let bad = |why: &str| format!("the event {id}: {why}");
    let (sig, text) = file.split_at_checked(64).ok_or(bad("cut off"))?;
    if id_of(text) != id_from_hex(id) {
        return Err(bad("isn't what its id says"));
    }
    let text = std::str::from_utf8(text).map_err(|_| bad("not UTF-8"))?;
    let mut rest = text.strip_prefix("ntwk 1\n").ok_or(bad("not of the old format"))?;
    let (mut author, mut sm, mut parents) = ("", id, Vec::new());
    let body = loop {
        let (line, after) = rest.split_once('\n').ok_or(bad("cut off"))?;
        rest = after;
        match line.split_once(' ') {
            Some(("author", a)) => author = a,
            Some(("sm", s)) => sm = s,
            Some(("parent", p)) => parents.push(p.to_string()),
            Some(("body", n)) if n.parse() == Ok(rest.len()) => break rest,
            _ => return Err(bad("malformed")),
        }
    };
    if !signed_by(author, id.as_bytes(), sig) {
        return Err(bad("isn't signed by its author"));
    }
    // everything follows the genesis, also what doesn't say so
    if parents.is_empty() && sm != id {
        parents.push(sm.to_string());
    }
    let (head, rest) = body.split_once("\n\n").unwrap_or((body, ""));
    let mut old = Old { id: id.into(), sm: sm.into(), author: author.into(), parents, kind: String::new(), head: head.into(), rest: rest.into() };
    old.kind = old.get("kind").to_string();
    Ok(old)
}

/// The node stores in a folder: it, or a home's (its keeper's and its commands')
fn stores(at: &Path) -> Result<Vec<PathBuf>, String> {
    let mut all = vec![at.to_path_buf(), at.join("node"), at.join("keep/node")];
    all.extend(std::fs::read_dir(at.join("spare")).into_iter().flatten().flatten().map(|d| d.path().join("node")));
    all.retain(|d| d.join("log").exists());
    if all.is_empty() {
        return Err(format!("{}: no store there", at.display()));
    }
    Ok(all)
}

/// What stores hold: the events of the old format, and the files of ones moved already, by new id
fn read(from: &[PathBuf]) -> Result<(BTreeMap<String, Old>, Files), String> {
    let (mut old, mut moved) = (BTreeMap::new(), Files::new());
    for dir in from.iter().map(|f| stores(f)).collect::<Result<Vec<_>, _>>()?.concat() {
        // the log first: a node that's up writes an event's file before its line
        let log = std::fs::read_to_string(dir.join("log")).map_err(|e| format!("{}: {e}", dir.join("log").display()))?;
        for id in log.lines().filter_map(|l| l.split(' ').next()) {
            let path = dir.join("events").join(id);
            let file = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if !is_hex(id) {
                moved.insert(id.to_string(), file);
            } else if !old.contains_key(id) {
                old.insert(id.to_string(), read_old(id, &file)?);
            }
        }
    }
    Ok((old, moved))
}

// ── the old rules ───────────────────────────────────────────────────────────

/// What the old rules made of the events
struct Judged<'a> {
    all: &'a BTreeMap<String, Old>,
    /// of each event whose whole past is here: its depth in its machine
    depth: BTreeMap<&'a str, u32>,
    counts: BTreeSet<&'a str>,
    /// by project: who was ever a member, and the first event that made them one
    joined: BTreeMap<&'a str, BTreeMap<&'a str, &'a str>>,
}

impl<'a> Judged<'a> {
    fn new(all: &'a BTreeMap<String, Old>) -> Self {
        let mut j = Judged { all, depth: BTreeMap::new(), counts: BTreeSet::new(), joined: BTreeMap::new() };
        let mut left: Vec<&Old> = all.values().collect();
        loop {
            let before = left.len();
            left.retain(|e| {
                let depth = if e.genesis() { Some(0) } else { e.parents.iter().map(|p| j.depth.get(p.as_str())).collect::<Option<Vec<_>>>().and_then(|d| Some(**d.iter().max()? + 1)) };
                depth.map(|d| j.depth.insert(&e.id, d)).is_none()
            });
            if left.len() == before {
                break;
            }
        }
        let mut order: Vec<&Old> = all.values().filter(|e| j.depth.contains_key(e.id.as_str())).collect();
        order.sort_by_key(|e| (j.depth[e.id.as_str()], &e.id));
        // who's a member of what first: a ticket's events are judged by that
        for project in [true, false] {
            for e in order.iter().filter(|e| matches!(e.kind.as_str(), "project" | "add" | "remove") == project) {
                if j.judge(e) {
                    j.counts.insert(&e.id);
                    if matches!(e.kind.as_str(), "project" | "add") {
                        let of = j.joined.entry(&e.sm).or_default();
                        for k in j_named(e) {
                            of.entry(k).or_insert(&e.id);
                        }
                    }
                }
            }
        }
        j
    }

    fn judge(&self, e: &Old) -> bool {
        let genesis = self.all.get(&e.sm).filter(|_| e.genesis() || self.counts.contains(e.sm.as_str()));
        let Some(genesis) = genesis else { return false };
        let ever = |k: &str| self.joined.get(genesis.get("project")).is_some_and(|m| m.contains_key(k));
        match e.kind.as_str() {
            "project" => e.genesis() && !e.get("name").is_empty(),
            "add" | "remove" => genesis.kind == "project" && is_hex(e.get("key")) && self.members(&e.sm, Some(&self.past(e))).contains(e.author.as_str()),
            "ticket" => e.genesis() && !e.get("title").is_empty() && ever(&e.author),
            _ if genesis.kind != "ticket" || genesis.get("project") != e.get("project") => false,
            "status" => STATUSES.contains(&e.get("status")) && self.runs(e, genesis),
            "assign" => ever(e.get("key")) && self.runs(e, genesis),
            "comment" => ever(&e.author) && !e.rest.trim().is_empty(),
            "link" => ever(&e.author) && !e.get("ref").is_empty(),
            _ => false,
        }
    }

    fn runs(&self, e: &Old, genesis: &Old) -> bool {
        genesis.author == e.author || genesis.get("owner") == e.author || self.last(&e.sm, "assign", "key", Some(&self.past(e))) == Some(&e.author)
    }

    fn past(&self, e: &'a Old) -> BTreeSet<&'a str> {
        let (mut past, mut todo) = (BTreeSet::new(), vec![e]);
        while let Some(e) = todo.pop() {
            todo.extend(e.parents.iter().filter(|p| past.insert(p.as_str())).filter_map(|p| self.all.get(p)));
        }
        past
    }

    /// A machine's events that count, in order: all, or the ones in a past
    fn of(&self, sm: &str, past: Option<&BTreeSet<&str>>) -> Vec<&'a Old> {
        let mut of: Vec<&Old> = self.counts.iter().map(|id| &self.all[*id]).filter(|e| e.sm == sm && past.is_none_or(|p| p.contains(e.id.as_str()))).collect();
        of.sort_by_key(|e| (self.depth[e.id.as_str()], &e.id));
        of
    }

    fn members(&self, project: &str, past: Option<&BTreeSet<&str>>) -> BTreeSet<&'a str> {
        let mut members = BTreeSet::new();
        for e in self.of(project, past) {
            if e.kind == "remove" {
                members.remove(e.get("key"));
            } else {
                members.extend(j_named(e));
            }
        }
        members
    }

    fn last(&self, ticket: &str, kind: &str, line: &str, past: Option<&BTreeSet<&str>>) -> Option<&'a str> {
        self.of(ticket, past).into_iter().rev().find(|e| e.kind == kind).map(|e| e.get(line))
    }

    /// The nearest events before this one that count
    fn follows(&self, e: &'a Old) -> BTreeSet<&'a str> {
        let mut follows = BTreeSet::new();
        for p in e.parents.iter().filter_map(|p| self.all.get(p)) {
            if self.counts.contains(p.id.as_str()) {
                follows.insert(p.id.as_str());
            } else {
                follows.extend(self.follows(p));
            }
        }
        follows
    }
}

/// Who a genesis or an add makes a member
fn j_named(e: &Old) -> Vec<&str> {
    match e.kind.as_str() {
        "project" => e.head.lines().filter_map(|l| l.strip_prefix("member ")).filter(|k| is_hex(k)).chain([e.author.as_str()]).collect(),
        _ => vec![e.get("key")],
    }
}

// ── the new events ──────────────────────────────────────────────────────────

struct New {
    id: String,
    author: String,
    ntwk: Option<String>,
    parents: Vec<String>,
    text: Vec<u8>,
}

struct Moving<'a> {
    old: &'a Judged<'a>,
    /// by old id
    new: BTreeMap<&'a str, New>,
    /// every new event's past, itself included, by old id
    past: BTreeMap<&'a str, BTreeSet<&'a str>>,
}

impl<'a> Moving<'a> {
    /// The new id of an event that counts, once it's been written
    fn write(&mut self, id: &'a str) -> Result<String, String> {
        if let Some(n) = self.new.get(id) {
            return Ok(n.id.clone());
        }
        let e = &self.old.all[id];
        let project = if matches!(e.kind.as_str(), "project" | "add" | "remove") { &e.sm } else { e.get("project") };
        let mut follows = self.old.follows(e);
        for f in &follows {
            self.write(f)?;
        }
        if project != e.sm {
            let joined = &self.old.joined[project];
            let mut need = vec![joined[e.author.as_str()]];
            if e.kind == "assign" {
                need.push(joined[e.get("key")]);
            }
            for n in need {
                self.write(n)?;
                if !follows.iter().any(|f| self.past[f].contains(n)) {
                    follows.insert(n);
                }
            }
        }
        let mut past: BTreeSet<&str> = follows.iter().flat_map(|f| self.past[f].iter().copied()).collect();
        past.insert(id);

        let key = |line: &str, k: &str| format!("{line} {}\n", key_from_hex(k));
        let mut body = format!("kind {}\n", e.kind);
        match e.kind.as_str() {
            "project" => {
                body += &format!("name {}\n", e.get("name"));
                for m in e.head.lines().filter_map(|l| l.strip_prefix("member ")).filter(|k| is_hex(k)) {
                    body += &key("member", m);
                }
                body += &format!("nonce {}\n", e.get("nonce"));
            }
            "add" | "remove" => body += &key("key", e.get("key")),
            "ticket" => {
                let parent = e.get("parent");
                if is_hex(parent) {
                    let new = match self.old.counts.get(parent) {
                        Some(p) if self.old.all[*p].get("project") == project => self.write(p)?,
                        // elsewhere, or lost: by the id it had
                        _ => id_from_hex(parent),
                    };
                    body += &format!("parent-ticket {new}\n");
                }
                if is_hex(e.get("owner")) {
                    body += &key("owner", e.get("owner"));
                }
                body += &format!("title {}\nnonce {}\nwas {}\n\n{}", e.get("title"), e.get("nonce"), id_from_hex(id), e.rest);
            }
            _ => {
                body += &format!("ticket {}\n", self.new[e.sm.as_str()].id);
                match e.kind.as_str() {
                    "status" => body += &format!("status {}\n", e.get("status")),
                    "assign" => body += &key("key", e.get("key")),
                    "link" => body += &format!("ref {}\n", e.get("ref")),
                    _ => body += &format!("\n{}", e.rest),
                }
            }
        }
        let ntwk = if e.kind == "project" { None } else { Some(self.write(self.old.counts.get(project).ok_or("a ticket of no project")?)?) };
        let author = key_from_hex(&e.author);
        let mut parents: Vec<String> = follows.iter().map(|f| self.new[f].id.clone()).collect();
        parents.sort();
        let text = encode(ntwk.as_deref(), &author, &parents, body.as_bytes()).map_err(|why| format!("the event {id}, moved: {why}"))?;
        let new = id_of(&text);
        self.new.insert(id, New { id: new.clone(), author, ntwk, parents, text });
        self.past.insert(id, past);
        Ok(new)
    }
}

/// The keys here, by their public halves
fn keys(dir: &Path) -> Result<BTreeMap<String, (&'static str, SigningKey)>, String> {
    let mut keys = BTreeMap::new();
    for name in KEYS {
        let path = dir.join(format!("{name}.key"));
        let hex = match std::fs::read_to_string(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            r => r.map_err(|e| format!("{}: {e}", path.display()))?,
        };
        // a key file is its seed's hex, which reads as a key's does
        let seed = key_bytes(&key_from_hex(hex.trim())).ok_or(format!("{}: not a key", path.display()))?;
        let key = SigningKey::from_bytes(&seed);
        keys.insert(key_from_hex(&key.verifying_key().as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>()), (name, key));
    }
    Ok(keys)
}

// ── what there is, to compare ───────────────────────────────────────────────

/// A project's name, creator and members; its tickets by id, each its lines and what happened to it
#[derive(Debug, PartialEq)]
struct Is {
    projects: BTreeMap<String, (String, String, BTreeSet<String>)>,
    tickets: BTreeMap<String, Vec<(String, String)>>,
}

fn was(old: &Judged, new: &BTreeMap<&str, New>) -> Is {
    let bare = |id: &str| new.get(id).and_then(|n| hex_of_id(&n.id)).unwrap_or(id).to_string();
    let (mut projects, mut tickets) = (BTreeMap::new(), BTreeMap::new());
    for e in old.counts.iter().map(|id| &old.all[*id]).filter(|e| e.genesis()) {
        if e.kind == "project" {
            let members = old.members(&e.id, None).into_iter().map(String::from).collect();
            projects.insert(bare(&e.id), (e.get("name").to_string(), e.author.clone(), members));
            continue;
        }
        let key = |k: &str| if is_hex(k) { k.to_string() } else { String::new() };
        let mut is: Vec<(String, String)> = [
            ("project", bare(e.get("project"))),
            ("parent", key(e.get("parent")).split_whitespace().next().map_or(String::new(), bare)),
            ("title", e.get("title").into()),
            ("body", e.rest.clone()),
            ("reporter", e.author.clone()),
            ("owner", key(e.get("owner"))),
            ("status", old.last(&e.id, "status", "status", None).unwrap_or("open").into()),
            ("assignee", old.last(&e.id, "assign", "key", None).unwrap_or("").into()),
        ]
        .map(|(n, v)| (n.to_string(), v))
        .into();
        is.extend(old.of(&e.id, None).into_iter().filter(|c| !c.genesis()).map(|c| {
            let said = match c.kind.as_str() {
                "status" => c.get("status"),
                "assign" => c.get("key"),
                "link" => c.get("ref"),
                _ => &c.rest,
            };
            (format!("{} by {}", c.kind, c.author), said.to_string())
        }));
        tickets.insert(bare(&e.id), is);
    }
    Is { projects, tickets }
}

async fn is(app: &App) -> Result<Is, String> {
    let projects = app.projects().await?.into_iter().map(|p| (p.id, (p.name, p.author, p.members.into_iter().collect()))).collect();
    let mut tickets = BTreeMap::new();
    for t in app.tickets().await? {
        let mut is: Vec<(String, String)> = [
            ("project", t.project_id),
            ("parent", t.parent.unwrap_or_default()),
            ("title", t.title),
            ("body", t.body),
            ("reporter", t.reporter),
            ("owner", t.owner.unwrap_or_default()),
            ("status", t.status),
            ("assignee", t.assignee.unwrap_or_default()),
        ]
        .map(|(n, v)| (n.to_string(), v))
        .into();
        is.extend(app.changes(&t.id).await?.into_iter().map(|c| (format!("{} by {}", c.kind, c.author), c.text)));
        tickets.insert(t.id, is);
    }
    Ok(Is { projects, tickets })
}

/// Have the rules read a store of these, and compare
async fn check(files: &[(&New, Option<Vec<u8>>)], want: &Is) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let home = dir.path().join("home");
    // a node doesn't check what's in its own store, so it takes ones not signed here too
    write_store(&home.join("node"), files.iter().map(|(n, f)| (*n, f.clone().unwrap_or_else(|| [&[0; 64], n.text.as_slice()].concat()))))?;
    let opts = Options { home: home.clone(), keys: dir.path().join("keys"), sync: UNLISTED.to_string(), peers_dir: None, signs: Signs::Me };
    let app = App::run_spare(opts, true, &dir.path().join("spare"), false).await?;
    let (mut last, mut since) = (is(&app).await?, tokio::time::Instant::now());
    loop {
        let got = is(&app).await?;
        if got == *want {
            return Ok(());
        }
        if got != last {
            (last, since) = (got, tokio::time::Instant::now());
        } else if since.elapsed() > SETTLED {
            let mut wrong: Vec<String> = want.projects.iter().filter(|(id, p)| got.projects.get(*id) != Some(p)).map(|(_, p)| format!("the project {}", p.0)).collect();
            wrong.extend(want.tickets.iter().filter(|(id, t)| got.tickets.get(*id) != Some(t)).map(|(id, t)| {
                let differs = got.tickets.get(id).map(|g| t.iter().zip(g).filter(|(a, b)| a != b).map(|(a, b)| format!("{a:?}, now {b:?}")).next().unwrap_or("what happened to it".into()));
                format!("the ticket {:?}: {}", t[2].1, differs.unwrap_or("gone".into()))
            }));
            return Err(format!("the new rules make something else of these, so nothing was written:\n  {}", wrong.join("\n  ")));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A node's store, as the node writes it
fn write_store<'a>(node: &Path, files: impl Iterator<Item = (&'a New, Vec<u8>)>) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", node.display());
    std::fs::create_dir_all(node.join("events")).map_err(failed)?;
    let mut log = String::new();
    for (n, file) in files {
        std::fs::write(node.join("events").join(&n.id), file).map_err(failed)?;
        let parents = if n.parents.is_empty() { "-".to_string() } else { n.parents.join(",") };
        log += &format!("{} {} {} {parents}\n", n.id, n.ntwk.as_deref().unwrap_or("-"), n.author);
    }
    std::fs::write(node.join("log"), log).map_err(failed)
}

// ── migrate ─────────────────────────────────────────────────────────────────

/// Move what's in the stores at `from` to `home`, signed with the keys in `keys`: answers what it did,
/// in words. With `dry`, it does all but write
pub async fn migrate(from: &[PathBuf], home: &Path, keys_dir: &Path, dry: bool) -> Result<String, String> {
    let node = home.join("node");
    // held until it's written: no keeper starts in it meanwhile
    let _lock = if dry { None } else { Some(crate::lock(home)?.ok_or(format!("{} is in use", home.display()))?) };
    if !dry && node.exists() {
        return Err(format!("{} is there already: move it away", node.display()));
    }
    let (old, moved) = read(from)?;
    let judged = Judged::new(&old);
    let mut moving = Moving { old: &judged, new: BTreeMap::new(), past: BTreeMap::new() };
    for id in &judged.counts {
        moving.write(id)?;
    }
    let keys = keys(keys_dir)?;
    let mut said = format!("read {} events of the old format\n", old.len());
    let short = |id: &str| id[..12].to_string();
    for (id, e) in old.iter().filter(|(id, _)| !judged.counts.contains(id.as_str())) {
        let why = if judged.depth.contains_key(id.as_str()) { "didn't count" } else { "waited for one that isn't here" };
        said += &format!("  left: {} {}, by {}: it {why}\n", e.kind, short(id), &e.author[..8]);
    }

    // a store's order: what an event follows before it
    let mut order: Vec<(&str, &New)> = moving.new.iter().map(|(id, n)| (*id, n)).collect();
    order.sort_by_key(|(id, n)| (moving.past[id].len(), &n.id));
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    let mut files = Vec::new();
    for (_, n) in &order {
        let to_sign = to_sign(&n.id);
        let author = hex_of_key(&n.author).unwrap_or_default();
        let (who, sig) = match (keys.get(&n.author), moved.get(&n.id)) {
            (Some((name, key)), _) => (format!("signed again with {name}, {}", &author[..8]), Some(key.sign(to_sign.as_bytes()).to_bytes().to_vec())),
            (None, Some(f)) if f.get(64..) == Some(&n.text) && signed_by(author, to_sign.as_bytes(), &f[..64]) => (format!("signed already by {}", &author[..8]), Some(f[..64].to_vec())),
            _ => (format!("NOT HERE: the key {author} is on another machine"), None),
        };
        *by.entry(who).or_default() += 1;
        files.push((*n, sig.map(|s| [s, n.text.clone()].concat())));
    }
    let want = was(&judged, &moving.new);
    check(&files, &want).await?;

    said += &format!("moved {} events, ids {}:\n", files.len(), {
        let ids: BTreeSet<&str> = files.iter().map(|(n, _)| n.id.as_str()).collect();
        // two machines that say the same here have the same events
        &id_of(ids.into_iter().collect::<Vec<_>>().join("\n").as_bytes())[7..19]
    });
    for (who, n) in &by {
        said += &format!("  {n} {who}\n");
    }
    for (id, (name, _, members)) in &want.projects {
        let of: Vec<_> = want.tickets.values().filter(|t| t[0].1 == *id).collect();
        let n = |kind: &str| of.iter().flat_map(|t| &t[8..]).filter(|(k, _)| k.split(' ').next() == Some(kind)).count();
        let statuses: Vec<String> = STATUSES.iter().map(|s| format!("{} {s}", of.iter().filter(|t| t[6].1 == *s).count())).collect();
        said += &format!("project {name}, now {}: {} members, {} tickets ({}; {} assigned)\n", short(id), members.len(), of.len(), statuses.join(", "), of.iter().filter(|t| !t[7].1.is_empty()).count());
        said += &format!("  {} comments, {} links, {} statuses, {} assigns\n", n("comment"), n("link"), n("status"), n("assign"));
    }
    said += "the new rules make the same of them: every project, member, ticket, status, assignee, comment and link\n";
    if dry {
        return Ok(said + "a dry run: nothing was written\n");
    }
    // whole or not at all
    let making = home.join("node.moving");
    if making.exists() {
        return Err(format!("{} is there, of one that was stopped: remove it", making.display()));
    }
    let signed = by.values().sum::<usize>() - files.iter().filter(|(_, f)| f.is_none()).count();
    write_store(&making, files.into_iter().filter_map(|(n, f)| Some((n, f?))))?;
    std::fs::rename(&making, &node).map_err(|e| format!("{}: {e}", node.display()))?;
    Ok(said + &format!("wrote {signed} events to {}\n", node.display()))
}
