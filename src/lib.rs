//! ntwk-tickets, from a host: run the app, and talk to its tickets core.
//!
//! [`App::run`] starts a Theater runtime (runtime.rs) and the root actor in it, which spawns the
//! app's node and tickets core as its children. The commands and the tests are this host: they call
//! the core through [`App`].

pub mod follow;
pub mod migrate;
pub mod names;
pub mod runtime;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ntwk_host::theater::actor::ActorHandle;
use ntwk_host::theater::id::TheaterId;
use ntwk_host::theater::pack_bridge::{Value, ValueType};
use runtime::Uncalled;

/// Where tickets cores on this machine list themselves, to find each other: `$NTWK_PEERS/tickets`
pub fn default_peers_dir() -> PathBuf {
    ntwk_syncer::default_peers_dir().join("tickets")
}

pub const STATUSES: [&str; 4] = ["open", "in-progress", "done", "closed"];
/// What a review may say of a plan
pub const VERDICTS: [&str; 3] = ["approve", "changes", "ask"];

/// The longest name of a repo, in bytes: the rules' own
pub const MAX_REPO: usize = 64;

/// Whether a plan can have this as a target: a repo's name, of at most [`MAX_REPO`] letters, digits, -, _ and ., so no path, branch or PR
pub fn is_repo(x: &str) -> bool {
    x.len() <= MAX_REPO && !matches!(x, "" | "." | "..") && !x.starts_with('-') && x.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Project {
    /// what it goes by here: its name, or the start of its id if another has the same name
    pub name: String,
    pub id: String,
    /// who started it: its creator
    pub author: String,
    /// keys
    pub members: Vec<String>,
    /// the members its creator has named managers
    pub managers: Vec<String>,
    pub tickets: u32,
    /// false while it's being joined and hasn't arrived
    pub here: bool,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Ticket {
    /// what it goes by here: `t-`, and the start of its id
    pub name: String,
    pub id: String,
    /// the id it had before it was moved to this format ([`migrate`]), if it was: a name for it too
    pub was: Option<String>,
    /// what its project goes by here
    pub project: String,
    pub project_id: String,
    /// the ticket it's part of, by id
    pub parent: Option<String>,
    pub title: String,
    pub body: String,
    /// who opened it: a key
    pub reporter: String,
    /// whose runner opened it, if one did: a key. It gives them no rights
    pub owner: Option<String>,
    /// who's to do it: a key
    pub assignee: Option<String>,
    /// one of [`STATUSES`]
    pub status: String,
    /// the last of its plans, by id
    pub plan: Option<String>,
    /// how that plan stands, one of [`VERDICTS`]: `approve` if any review of it says so, else what the last one
    /// says; none while it has none
    pub verdict: Option<String>,
    pub comments: u32,
    pub links: u32,
}

/// What happened to a ticket after it was opened
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Change {
    pub id: String,
    pub author: String,
    /// status, assign, comment, link, plan or plan-review
    pub kind: String,
    /// the status, the assignee's key, what was said (also in a plan or a review), or what it links to
    pub text: String,
    /// a plan's: the repos it changes, by name
    pub targets: Vec<String>,
    /// a plan-review's: the plan, by id, and one of [`VERDICTS`]
    pub plan: Option<String>,
    pub verdict: Option<String>,
    pub parents: Vec<String>,
    pub depth: u32,
}

/// A core this one is connected to
#[derive(Debug, Clone, PartialEq)]
pub struct Peer {
    /// empty until it has proved it
    pub key: String,
    /// the ids of the projects synced with it
    pub projects: Vec<String>,
}

/// Who signs what's written. The node is yours whoever it is, and syncs as you
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signs {
    /// you, with `ntwk-me`
    Me,
    /// comments, links, statuses, plans, reviews and new tickets by this machine's runner, for one of its agents, with
    /// `ntwk-runner`, which has to be there; anything else by you
    Runner,
    /// everything by the agent that coordinates the others for you, with `ntwk-coordinator`, made if
    /// there's none yet
    Coordinator,
}

/// What to run
pub struct Options {
    /// the app's files: its node's store is `home/node`
    pub home: PathBuf,
    /// your keys ([`ntwk_host::default_keys`])
    pub keys: PathBuf,
    /// where the core syncs. On port 0 (any free one) no other core can be told where it is, so it
    /// isn't listed: it connects to the ones that are ([`UNLISTED`])
    pub sync: String,
    /// where the cores on this machine list themselves (none: not listed, and finding no one)
    pub peers_dir: Option<PathBuf>,
    pub signs: Signs,
}

impl Options {
    /// Your keys, listed in [`default_peers_dir`]
    pub fn new(home: impl Into<PathBuf>, sync: String) -> Self {
        Options { home: home.into(), keys: ntwk_host::default_keys(), sync, peers_dir: Some(default_peers_dir()), signs: Signs::Me }
    }
}

/// Where a core syncs that others needn't find: any free port, unlisted. For an app that's gone
/// again soon, as every core keeps trying the addresses it has found
pub const UNLISTED: &str = "127.0.0.1:0";

/// How often an unlisted core looks for others
const LOOK: Duration = Duration::from_secs(1);

/// How long nothing new must arrive for [`App::caught_up`], and the longest it waits for that
const QUIET: Duration = Duration::from_millis(500);
const PATIENCE: Duration = Duration::from_secs(5);

/// How many homes [`App::run_spare`] tries
const SPARES: u32 = 1000;

/// A home is one app's at a time: its node reads its store once, at start, and then only adds to
/// it. None: another app has it. The lock goes with the file, however the process ends
fn lock(home: &Path) -> Result<Option<File>, String> {
    std::fs::create_dir_all(home).map_err(|e| format!("{}: {e}", home.display()))?;
    let path = home.join("lock");
    let file = File::options().create(true).truncate(false).write(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(format!("{}: {e}", path.display())),
    }
}

/// The addresses listed in a peers folder
fn listed(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries.filter_map(|e| std::fs::read_to_string(e.ok()?.path()).ok()).map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect()
}

/// Tell the root of every core listed in `dir`: it connects to the ones new to it
async fn meet(root: &ActorHandle, dir: &Path) {
    for address in listed(dir) {
        let _ = runtime::call(root, "ntwk:tickets/peers.add-peer", vec![s(&address)]).await;
    }
}

/// A task that ends with its owner
struct Task(tokio::task::JoinHandle<()>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What to say when the app in `home`, or a part of it, has ended
fn ended(home: &Path, e: &str) -> String {
    format!("the app in {} has ended, or part of it ({e}). If it does each time, its node can't read its store, {}", home.display(), home.join("node").display())
}

/// The app, running. Dropping it takes it out of the peers folder
pub struct App {
    runtime: runtime::Runtime,
    root: ActorHandle,
    key: String,
    writer: String,
    as_runner: bool,
    sync: String,
    _discovery: ntwk_syncer::Discovery,
    _looking: Option<Task>,
    home: PathBuf,
    _lock: File,
}

impl App {
    pub async fn run(opts: Options) -> Result<App, String> {
        match lock(&opts.home)? {
            Some(l) => App::run_locked(opts, l, true).await,
            None => Err(format!("{} is in use by another ntwk-tickets", opts.home.display())),
        }
    }

    /// Run in the first home no other app is using: `opts.home` itself if `first`, then the
    /// folders `1`, `2`, ... in `spares`. So any number run at once, each with a node store of its
    /// own, which it keeps for whoever is next. With `logs`, what its actors log goes to stdout
    pub async fn run_spare(mut opts: Options, first: bool, spares: &Path, logs: bool) -> Result<App, String> {
        if first {
            if let Some(l) = lock(&opts.home)? {
                return App::run_locked(opts, l, logs).await;
            }
        }
        for n in 1..=SPARES {
            let home = spares.join(n.to_string());
            if let Some(l) = lock(&home)? {
                opts.home = home;
                return App::run_locked(opts, l, logs).await;
            }
        }
        Err(format!("every home in {} is in use", spares.display()))
    }

    async fn run_locked(opts: Options, lock: File, logs: bool) -> Result<App, String> {
        // asking for a key makes it, and a new one would be no runner's
        if opts.signs == Signs::Runner && !opts.keys.join("ntwk-runner.key").exists() {
            return Err(format!("no runner's key here: a runner makes one, {}", opts.keys.join("ntwk-runner.key").display()));
        }
        let home = std::fs::canonicalize({
            std::fs::create_dir_all(&opts.home).map_err(|e| format!("{}: {e}", opts.home.display()))?;
            &opts.home
        })
        .map_err(|e| e.to_string())?;
        let listen = vec![opts.sync.clone()];
        let runtime = runtime::start(&home, &opts.keys, listen.clone(), logs)?;
        let root = runtime.spawn_root(&home, listen, opts.signs).await?;
        let setup = match opts.signs {
            Signs::Me => "ntwk:tickets/app.setup",
            Signs::Runner => "ntwk:tickets/app.setup-as-runner",
            Signs::Coordinator => "ntwk:tickets/app.setup-as-coordinator",
        };
        runtime::ask(&root, setup, vec![s(&home.to_string_lossy()), s(&opts.sync), s(ntwk_host::NODE_MANIFEST)]).await.map_err(|e| match e {
            Uncalled::Refused(e) => e,
            Uncalled::Ended(e) => ended(&home, &e),
        })?;
        let unlisted = opts.sync.ends_with(":0");
        let list_in = if unlisted { None } else { opts.peers_dir.clone() };
        let discovery = ntwk_syncer::discover(root.clone(), "ntwk:tickets/peers", opts.sync.clone(), list_in)?;
        let looking = match opts.peers_dir.filter(|_| unlisted) {
            Some(dir) => {
                // once now, so whoever is up is connected to by the time this answers
                meet(&root, &dir).await;
                let root = root.clone();
                Some(Task(tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(LOOK).await;
                        meet(&root, &dir).await;
                    }
                })))
            }
            None => None,
        };
        let mut app = App { runtime, root, key: String::new(), writer: String::new(), as_runner: opts.signs == Signs::Runner, sync: opts.sync, _discovery: discovery, _looking: looking, home, _lock: lock };
        app.key = text(app.call("me", vec![]).await?);
        app.writer = text(app.call("writer", vec![]).await?);
        Ok(app)
    }

    /// The core the root is running now
    pub async fn core(&self) -> Result<(TheaterId, ActorHandle), String> {
        let id = text(runtime::call(&self.root, "ntwk:tickets/app.core", vec![]).await?);
        let id = TheaterId::parse(&id).map_err(|e| e.to_string())?;
        Ok((id, self.runtime.handle(id).await?))
    }

    async fn call(&self, f: &str, args: Vec<Value>) -> Result<Value, String> {
        // the root answers, and has no core, or the core it says has ended since
        self.call_one(f, args).await.map(|(_, v)| v)
    }

    /// The same, with which core it was that answered
    async fn call_one(&self, f: &str, args: Vec<Value>) -> Result<(TheaterId, Value), String> {
        let (id, core) = self.core().await.map_err(|e| ended(&self.home, &e))?;
        let answered = runtime::ask(&core, &format!("ntwk:tickets/core.{f}"), args).await.map_err(|e| match e {
            Uncalled::Refused(e) => e,
            Uncalled::Ended(e) => ended(&self.home, &e),
        })?;
        Ok((id, answered))
    }

    /// My key: how my nodes know each other, and who I write as (but see [`App::writer`])
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The key that signs what's written: mine, or the coordinator's ([`Signs::Coordinator`])
    pub fn writer(&self) -> &str {
        &self.writer
    }

    /// Where it syncs
    pub fn listen(&self) -> &str {
        &self.sync
    }

    /// The runtime, for a test that reaches into it
    pub fn runtime(&self) -> &runtime::Runtime {
        &self.runtime
    }

    pub async fn projects(&self) -> Result<Vec<Project>, String> {
        let v = self.call("projects", vec![]).await?;
        let mut projects: Vec<Project> = items(&v)
            .iter()
            .map(|p| Project {
                name: string(field(p, "name")),
                id: string(field(p, "id")),
                author: string(field(p, "author")),
                members: strings(field(p, "members")),
                managers: strings(field(p, "managers")),
                tickets: u32_of(field(p, "tickets")),
                here: matches!(field(p, "here"), Some(Value::Bool(true))),
            })
            .collect();
        names::name_projects(&mut projects);
        Ok(projects)
    }

    /// Every ticket, of every project here
    pub async fn tickets(&self) -> Result<Vec<Ticket>, String> {
        let projects = self.projects().await?;
        let v = self.call("tickets", vec![]).await?;
        let mut tickets: Vec<Ticket> = items(&v).iter().map(|t| ticket(t, &projects)).collect();
        names::name_tickets(&mut tickets);
        Ok(tickets)
    }

    /// A ticket's changes, in order
    pub async fn changes(&self, ticket: &str) -> Result<Vec<Change>, String> {
        let v = self.call("changes", vec![s(ticket)]).await?;
        Ok(items(&v).iter().map(change).collect())
    }

    /// The tickets that something happened to since a core answered `after`, each with its changes, as of one moment.
    /// Another core than the last time counts from 0 again, so what it answers then is to be asked from 0
    async fn changed(&self, after: u64) -> Result<News, String> {
        let (core, v) = self.call_one("changed", vec![Value::U64(after)]).await?;
        // after that: a project may arrive between the two, and a follower tells of a ticket once
        let projects = self.projects().await?;
        let now = match field(&v, "now") {
            Some(Value::U64(n)) => *n,
            _ => 0,
        };
        let whole = |w: &Value| Some((ticket(field(w, "ticket")?, &projects), items(field(w, "changes")?).iter().map(change).collect()));
        Ok(News { core, now, tickets: field(&v, "tickets").map(|t| items(t).iter().filter_map(whole).collect()).unwrap_or_default(), others: strings(field(&v, "others")) })
    }

    /// A ticket and its changes, as of one moment (none, if it isn't here)
    pub async fn ticket(&self, id: &str) -> Result<Option<(Ticket, Vec<Change>)>, String> {
        loop {
            let Some(before) = self.tickets().await?.into_iter().find(|t| t.id == id) else { return Ok(None) };
            let changes = self.changes(id).await?;
            // the core answers one question at a time, and more may arrive between two
            if self.tickets().await?.into_iter().find(|t| t.id == id).as_ref() == Some(&before) && self.changes(id).await? == changes {
                return Ok(Some((before, changes)));
            }
        }
    }

    // Each of these writes an event and answers its id. Projects and tickets are named by their
    // whole ids ([`names::find_project`] and [`names::find_ticket`] have them from shorter ones)

    /// Start a project, with these members (keys) and me: its id
    pub async fn start(&self, name: &str, members: &[String]) -> Result<String, String> {
        self.call("start", vec![s(name), list(members)]).await.map(text)
    }

    /// Add a member to a project, by key
    pub async fn add(&self, project: &str, key: &str) -> Result<String, String> {
        self.call("add", vec![s(project), s(key)]).await.map(text)
    }

    pub async fn remove(&self, project: &str, key: &str) -> Result<String, String> {
        self.call("remove", vec![s(project), s(key)]).await.map(text)
    }

    /// Name a member a manager, who may set any ticket's status and assignee: only the project's
    /// creator may
    pub async fn manager(&self, project: &str, key: &str) -> Result<String, String> {
        self.call("manager", vec![s(project), s(key)]).await.map(text)
    }

    /// Open a ticket: its id
    pub async fn open(&self, project: &str, title: &str, body: &str) -> Result<String, String> {
        self.open_under(project, title, body, "").await
    }

    /// The same, as part of another ticket of the project (its id; empty: of none)
    pub async fn open_under(&self, project: &str, title: &str, body: &str, parent: &str) -> Result<String, String> {
        self.call("open", vec![s(project), s(title), s(body), s(parent), Value::Bool(self.as_runner)]).await.map(text)
    }

    /// One of [`STATUSES`]
    pub async fn set_status(&self, ticket: &str, status: &str) -> Result<String, String> {
        self.call("status", vec![s(ticket), s(status), Value::Bool(self.as_runner)]).await.map(text)
    }

    /// Give a ticket to a member of its project, by key
    pub async fn assign(&self, ticket: &str, key: &str) -> Result<String, String> {
        self.call("assign", vec![s(ticket), s(key)]).await.map(text)
    }

    pub async fn comment(&self, ticket: &str, said: &str) -> Result<String, String> {
        self.call("comment", vec![s(ticket), s(said), Value::Bool(self.as_runner)]).await.map(text)
    }

    pub async fn link(&self, ticket: &str, to: &str) -> Result<String, String> {
        self.call("link", vec![s(ticket), s(to), Value::Bool(self.as_runner)]).await.map(text)
    }

    /// Say how to do a ticket, in these repos ([`is_repo`])
    pub async fn plan(&self, ticket: &str, targets: &[String], said: &str) -> Result<String, String> {
        self.call("plan", vec![s(ticket), list(targets), s(said), Value::Bool(self.as_runner)]).await.map(text)
    }

    /// Say what you make of a ticket's plan (its whole id): one of [`VERDICTS`], and why, which only an
    /// approval may leave out
    pub async fn review(&self, ticket: &str, plan: &str, verdict: &str, said: &str) -> Result<String, String> {
        self.call("review", vec![s(ticket), s(plan), s(verdict), s(said), Value::Bool(self.as_runner)]).await.map(text)
    }

    /// Join a project I was added to, through the key of a member
    pub async fn join(&self, project: &str, via: &str) -> Result<(), String> {
        self.call("join", vec![s(project), s(via)]).await.map(|_| ())
    }

    /// Whether another node holds this event of a project: one with this key, or any if none. It's
    /// asked each time, and answers in its own: ask again until it's true
    pub async fn reached(&self, project: &str, event: &str, key: Option<&str>) -> Result<bool, String> {
        Ok(matches!(self.call("reached", vec![s(project), s(event), s(key.unwrap_or(""))]).await?, Value::Bool(true)))
    }

    /// The cores this one is connected to
    pub async fn connected(&self) -> Result<Vec<Peer>, String> {
        // a core that's up always answers this
        let v = runtime::call(&self.root, "ntwk:tickets/peers.connected", vec![]).await.map_err(|e| ended(&self.home, &e))?;
        Ok(items(&v).iter().map(|p| Peer { key: string(field(p, "key")), projects: strings(field(p, "projects")) }).collect())
    }

    pub async fn add_peer(&self, address: &str) -> Result<(), String> {
        runtime::call(&self.root, "ntwk:tickets/peers.add-peer", vec![s(address)]).await.map(|_| ())
    }

    /// Whether this app has caught up with the others it's connected to (none, if it's connected to
    /// none): each has shown its key, every project synced with it has arrived, and then nothing
    /// more has for a while ([`QUIET`]). The protocol doesn't say when a project is in step, so
    /// quiet is the best sign there is. Gives up on that after [`PATIENCE`], but not on a core that
    /// has yet to show its key when there's no other: that may be the only one there is
    pub async fn caught_up(&self) -> Result<Option<bool>, String> {
        self.settled(QUIET, false).await
    }

    /// The same, with nothing more arriving for this long. With `leave_out`, a ntwk that's known to be no project isn't
    /// waited for: a peer that has taken one up offers it for good. A command does wait, in vain, and then says that
    /// it may be behind: it starts with its store still to be read, and half a second of quiet may be in the middle of
    /// that (t-5abf6e93b13a). What stays up can take the time to be surer
    async fn settled(&self, quiet: Duration, leave_out: bool) -> Result<Option<bool>, String> {
        let start = tokio::time::Instant::now();
        let (mut last, mut since) = (None, start);
        loop {
            let peers = self.connected().await?;
            if peers.is_empty() {
                return Ok(None);
            }
            let met: Vec<Peer> = peers.iter().filter(|p| !p.key.is_empty()).cloned().collect();
            let (projects, news) = (self.projects().await?, self.changed(u64::MAX).await?);
            let here = |id: &String| projects.iter().any(|p| p.here && p.id == *id) || (leave_out && news.others.contains(id));
            let whole = met.len() == peers.len() && met.iter().all(|p| p.projects.iter().all(here));
            let any = !met.is_empty();
            let now = Some((met, projects, news.core, news.now));
            if now != last {
                (last, since) = (now, tokio::time::Instant::now());
            }
            if whole && since.elapsed() >= quiet {
                return Ok(Some(true));
            }
            if any && start.elapsed() >= PATIENCE {
                return Ok(Some(false));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub async fn status(&self) -> Result<String, String> {
        runtime::call(&self.root, "ntwk:tickets/peers.status", vec![]).await.map(text)
    }
}

/// What a core has learned of tickets
struct News {
    core: TheaterId,
    now: u64,
    tickets: Vec<(Ticket, Vec<Change>)>,
    /// the ntwks it holds the genesis of that aren't projects
    others: Vec<String>,
}

/// A ticket, but for what it goes by here: that depends on the others ([`names::name_tickets`])
fn ticket(t: &Value, projects: &[Project]) -> Ticket {
    let project_id = string(field(t, "project"));
    Ticket {
        name: String::new(),
        id: string(field(t, "id")),
        was: Some(string(field(t, "was"))).filter(|w| !w.is_empty()),
        project: projects.iter().find(|p| p.id == project_id).map(|p| p.name.clone()).unwrap_or_else(|| project_id.clone()),
        project_id,
        parent: Some(string(field(t, "parent"))).filter(|p| !p.is_empty()),
        title: string(field(t, "title")),
        body: string(field(t, "body")),
        reporter: string(field(t, "reporter")),
        owner: Some(string(field(t, "owner"))).filter(|o| !o.is_empty()),
        assignee: Some(string(field(t, "assignee"))).filter(|a| !a.is_empty()),
        status: string(field(t, "status")),
        plan: Some(string(field(t, "plan"))).filter(|p| !p.is_empty()),
        verdict: Some(string(field(t, "verdict"))).filter(|v| !v.is_empty()),
        comments: u32_of(field(t, "comments")),
        links: u32_of(field(t, "links")),
    }
}

fn change(c: &Value) -> Change {
    Change {
        id: string(field(c, "id")),
        author: string(field(c, "author")),
        kind: string(field(c, "kind")),
        text: string(field(c, "text")),
        targets: strings(field(c, "targets")),
        plan: Some(string(field(c, "plan"))).filter(|p| !p.is_empty()),
        verdict: Some(string(field(c, "verdict"))).filter(|v| !v.is_empty()),
        parents: strings(field(c, "parents")),
        depth: u32_of(field(c, "depth")),
    }
}

fn s(x: &str) -> Value {
    Value::String(x.to_string())
}

fn list(xs: &[String]) -> Value {
    Value::List { elem_type: ValueType::String, items: xs.iter().map(|x| s(x)).collect() }
}

fn text(v: Value) -> String {
    match v {
        Value::String(x) => x,
        other => format!("{other:?}"),
    }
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

fn string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(x)) => x.clone(),
        _ => String::new(),
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.map(|l| items(l).iter().map(|x| string(Some(x))).collect()).unwrap_or_default()
}

fn u32_of(v: Option<&Value>) -> u32 {
    match v {
        Some(Value::U32(n)) => *n,
        _ => 0,
    }
}
