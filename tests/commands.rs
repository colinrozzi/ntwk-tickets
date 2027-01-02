//! The one-shot commands, as a script runs them: the built binary, a process each, against a
//! keeper that's one too. Everything they'd share with yours (homes, keys, the peers folder) is in a
//! folder of the test's.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

mod peers;

use ntwk_tickets::{App, Options, Signs};
use serde_json::Value;

struct World {
    dir: tempfile::TempDir,
}

/// Someone: their keys and homes. Everyone's peers folder is the same, as on one machine
struct Someone<'a> {
    world: &'a World,
    name: &'static str,
}

/// A process that's stopped however the test ends
struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl World {
    fn new() -> World {
        World { dir: tempfile::tempdir().unwrap() }
    }

    fn at(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }

    fn me(&self) -> Someone<'_> {
        Someone { world: self, name: "me" }
    }

    fn listed(&self) -> usize {
        std::fs::read_dir(self.at("peers/tickets")).map_or(0, |d| d.count())
    }
}

impl Someone<'_> {
    fn home(&self) -> PathBuf {
        self.world.at(self.name).join("home")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ntwk-tickets"));
        c.args(args).env("NTWK_TICKETS_HOME", self.home()).env("NTWK_KEYS", self.world.at(self.name).join("keys")).env("NTWK_PEERS", self.world.at("peers"));
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    }

    /// A keeper, once it's up
    async fn keep(&self) -> Kill {
        let before = self.world.listed();
        let k = Kill(self.command(&["keep"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
        for _ in 0..600 {
            if self.world.listed() > before {
                return k;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the keeper didn't start");
    }

    /// Run a command to its end, with longer than its own minute: a debug build takes seconds to
    /// start, and many times that with every test at once
    fn cmd(&self, args: &[&str]) -> impl std::future::Future<Output = Output> + 'static {
        let mut all = vec![args[0], "--timeout", "300"];
        all.extend(&args[1..]);
        let c = self.command(&all).spawn().unwrap();
        async move { tokio::task::spawn_blocking(move || c.wait_with_output().unwrap()).await.unwrap() }
    }

    /// Run a command that should succeed: its stdout
    async fn ok(&self, args: &[&str]) -> String {
        let o = self.cmd(args).await;
        assert!(o.status.success(), "{args:?}: {o:?}");
        out(&o)
    }

    async fn json(&self, args: &[&str]) -> Value {
        let mut all = vec![args[0], "--json"];
        all.extend(&args[1..]);
        serde_json::from_str(&self.ok(&all).await).unwrap()
    }
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).trim().to_string()
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap()
}

/// How many events people said, of the ones in a node's store: not what the node itself worked out from them,
/// nor the vouch for it
fn events(node: &Path) -> usize {
    let log = std::fs::read_to_string(node.join("log")).unwrap_or_default();
    let files: Vec<Vec<u8>> = log.lines().map(|l| std::fs::read(node.join("events").join(l.split(' ').next().unwrap())).unwrap()).collect();
    let events: Vec<_> = files.iter().map(|f| ntwk_event::parse(&f[64..]).unwrap()).collect();
    let nodes: Vec<String> = events.iter().filter_map(ntwk_event::vouched).collect();
    events.iter().filter(|e| ntwk_event::vouched(e).is_none() && !nodes.contains(&e.author)).count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ticket_from_new_to_done() {
    let w = World::new();
    let me = w.me();
    let _k = me.keep().await;
    let p = me.json(&["project", "new", "ntwk"]).await;
    assert_eq!((text(&p["name"]), p["members"].as_array().unwrap().len()), ("ntwk", 1));
    let t = me.json(&["new", "ntwk", "Fix it", "it's", "--broken"]).await;
    let name = text(&t["name"]).to_string();
    assert_eq!(name, format!("t-{}", &text(&t["id"])[..6]));
    assert_eq!((text(&t["status"]), text(&t["body"]), &t["assignee"]), ("open", "it's --broken", &Value::Null));
    assert_eq!(events(&me.home().join("keep/node")), 2, "the keeper has it by the time the command is back");

    // each on a node of its own: by its short name, without its t-, and by its whole id
    let key = me.ok(&["me"]).await;
    assert!(me.ok(&["assign", &name, "me"]).await.starts_with(&format!("{name}  open")));
    assert!(me.ok(&["status", &name[2..], "in-progress"]).await.contains("in-progress"));
    me.ok(&["comment", text(&t["id"]), "on", "it"]).await;
    me.ok(&["link", &name, "https://example.com/pr/1"]).await;
    let whole = me.json(&["show", &name]).await;
    let changes: Vec<(&str, &str)> = whole["changes"].as_array().unwrap().iter().map(|c| (text(&c["kind"]), text(&c["text"]))).collect();
    assert_eq!(changes, [("assign", key.as_str()), ("status", "in-progress"), ("comment", "on it"), ("link", "https://example.com/pr/1")]);
    let shown = me.ok(&["show", &name]).await;
    assert!(shown.contains("on it") && shown.contains("https://example.com/pr/1"), "{shown}");

    // setting what's so already writes nothing
    let before = events(&me.home().join("keep/node"));
    me.ok(&["status", &name, "in-progress"]).await;
    me.ok(&["assign", &name, &key[..8]]).await;
    assert_eq!(events(&me.home().join("keep/node")), before);

    let other = me.json(&["project", "new", "other"]).await;
    me.ok(&["new", &text(&other["id"])[..6], "elsewhere"]).await;
    let list = |v: Value| v.as_array().unwrap().iter().map(|t| text(&t["title"]).to_string()).collect::<Vec<_>>();
    let (all, by_project, by_status, by_assignee) = tokio::join!(me.json(&["ls"]), me.json(&["ls", "--project", "other"]), me.json(&["ls", "--status", "in-progress"]), me.json(&["ls", "--assignee", "me"]));
    assert_eq!(list(all), ["Fix it", "elsewhere"]);
    assert_eq!((list(by_project), list(by_status), list(by_assignee)), (vec!["elsewhere".into()], vec!["Fix it".into()], vec!["Fix it".into()]));
    assert_eq!(me.json(&["projects"]).await.as_array().unwrap().len(), 2);

    let (a, b, c, d) = tokio::join!(me.cmd(&["show", "t-000000"]), me.cmd(&["new", "nowhere", "x"]), me.cmd(&["status", &name, "finished"]), me.cmd(&["assign", &name, "abcdef"]));
    assert_eq!([&a, &b, &c, &d].map(|o| o.status.code()), [Some(1), Some(1), Some(2), Some(1)]);
    assert!(err(&a).contains("no ticket t-000000") && err(&b).contains("no project nowhere") && err(&d).contains("no member"), "{a:?} {b:?} {d:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_no_other_node_nothing_is_written() {
    let w = World::new();
    let me = w.me();
    let (o, l) = tokio::join!(me.cmd(&["project", "new", "ghost"]), me.cmd(&["ls", "--json"]));
    assert_eq!(o.status.code(), Some(3), "{o:?}");
    assert!(err(&o).contains("no other node is up here") && err(&o).contains("nothing was written"), "{o:?}");
    // a read answers with what is here, and its exit code says that it's only that
    assert_eq!((l.status.code(), out(&l).as_str()), (Some(3), "[]"), "{l:?}");
    assert!(err(&l).contains("no other node is up"), "{l:?}");

    let k = me.keep().await;
    assert!(me.json(&["projects"]).await.as_array().unwrap().is_empty(), "nothing waited for the keeper");
    me.ok(&["project", "new", "real"]).await;
    let t = me.json(&["new", "real", "x"]).await;
    // one that was killed, and so is still listed, isn't one that's up
    drop(k);
    assert_eq!(w.listed(), 1);
    let o = me.cmd(&["status", text(&t["name"]), "done"]).await;
    assert_eq!(o.status.code(), Some(3), "{o:?}");
    let name = text(&t["name"]);
    let shown = me.cmd(&["show", "--json", name]).await;
    assert_eq!(serde_json::from_str::<Value>(&out(&shown)).unwrap()["id"], t["id"]);
    let (listed, projects) = (me.cmd(&["ls"]).await, me.cmd(&["projects"]).await);
    for (o, what) in [(&shown, name), (&listed, name), (&projects, "real")] {
        assert!(o.status.code() == Some(3) && out(o).contains(what) && err(o).contains("no other node is up here"), "{o:?}");
    }
    // what isn't known here may be elsewhere, and the last line says so; any other failure is one all the same
    let (not, wrong, mine) = (me.cmd(&["show", "t-ffffffffffff"]).await, me.cmd(&["ls", "--assignee", "alice"]).await, me.cmd(&["me"]).await);
    let why = err(&not);
    let last = why.lines().last().unwrap();
    assert!(not.status.code() == Some(3) && last.contains("no ticket") && last.contains("no other node is up here"), "{not:?}");
    assert_eq!((wrong.status.code(), mine.status.code()), (Some(1), Some(0)), "{wrong:?} {mine:?}");
    let stores = std::fs::read_dir(me.home().join("spare")).unwrap();
    assert_eq!(stores.map(|d| events(&d.unwrap().path().join("node"))).max(), Some(2));
}

/// The keeper may hold what's no project: a command doesn't wait for it to become one, or say that it's behind
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_command_catches_up_with_a_keeper_that_has_another_apps_ntwk() {
    let w = World::new();
    let me = w.me();
    let mut store = peers::Store::new();
    let fleet = store.event(None, &[], "kind fleet\n");
    store.put(&w.at("other"), 1);
    let opts = Options { home: w.at("other"), keys: w.at("me/keys"), sync: ntwk_syncer::free_address().unwrap(), peers_dir: Some(w.at("peers/tickets")), signs: Signs::Me };
    let other = App::run(opts).await.unwrap();
    // it offers that, as a node does that took it up from another
    other.join(fleet.trim_start_matches("sha256:"), other.key()).await.unwrap();
    me.ok(&["project", "new", "ntwk"]).await;
    let t = me.json(&["new", "ntwk", "x"]).await;
    let o = me.cmd(&["show", text(&t["name"])]).await;
    assert!(o.status.success() && err(&o).is_empty(), "{o:?}");
}

/// One of the nodes that are up stops answering, so no command can catch up with it. Each does what
/// it can, and says that it hasn't
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_command_that_hasnt_caught_up_says_so() {
    let w = World::new();
    let me = w.me();
    let opts = Options { home: w.at("other"), keys: w.at("me/keys"), sync: ntwk_syncer::free_address().unwrap(), peers_dir: Some(w.at("peers/tickets")), signs: Signs::Me };
    let other = App::run(opts).await.unwrap();
    let p = other.start("ntwk", &[]).await.unwrap();
    while !other.projects().await.unwrap().iter().any(|x| x.here && x.id == p) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let t = other.open(&p, "x", "").await.unwrap();
    let name = &t[..12];
    let behind = "hasn't caught up";
    let o = me.cmd(&["show", name]).await;
    assert!(o.status.success() && !err(&o).contains(behind), "{o:?}");

    // the same node again, through something that lets it show its key and then stops
    let stops = peers::Between { holds: Some((400, Duration::MAX)), ..Default::default() };
    std::fs::write(w.at("peers/tickets/stops"), peers::between(other.listen(), stops).await).unwrap();
    let (found, not) = tokio::join!(me.cmd(&["show", "--json", name]), me.cmd(&["show", "t-ffffffffffff"]));
    assert!(found.status.success() && err(&found).contains(behind), "{found:?}");
    assert_eq!(serde_json::from_str::<Value>(&out(&found)).unwrap()["id"], t.as_str());
    assert_eq!(not.status.code(), Some(1), "{not:?}");
    let why = err(&not);
    let last = why.lines().last().unwrap();
    assert!(last.contains("no ticket") && last.contains(behind), "{not:?}");

    // nor is a plan, or what `merged` is asked about. But a name that couldn't be one will never come
    let none = "ab".repeat(6);
    let (plan, merged, short, joined) =
        tokio::join!(me.cmd(&["review", name, &none, "approve"]), me.cmd(&["merged", "t-ffffffffffff"]), me.cmd(&["show", "t-ff"]), me.cmd(&["project", "join", &p, other.key()]));
    for (o, what) in [(plan, "no plan"), (merged, "no ticket")] {
        let why = err(&o);
        let last = why.lines().last().unwrap();
        assert!(last.contains(what) && last.contains(behind), "{o:?}");
    }
    let (plan, member) = tokio::join!(me.cmd(&["review", name, "abc", "approve"]), me.cmd(&["assign", name, "alice"]));
    for (o, what) in [(short, "isn't a ticket"), (plan, "no plan abc"), (member, "no member alice")] {
        let why = err(&o);
        let last = why.lines().last().unwrap();
        assert!(last.contains(what) && !last.contains(behind), "{o:?}");
    }
    assert!(joined.status.success() && err(&joined).contains("not all of the project may have come"), "{joined:?}");

    // it's written all the same, and as ever not done until another node has it
    let o = me.cmd(&["comment", name, "late"]).await;
    assert!(o.status.success() && err(&o).contains(behind), "{o:?}");
    assert!(other.changes(&t).await.unwrap().iter().any(|c| c.text == "late"));
}

/// A command in a home with an event its node can't read says which home, and doesn't answer without it
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_command_whose_store_cant_be_read_says_where() {
    let w = World::new();
    let me = w.me();
    let k = me.keep().await;
    me.ok(&["project", "new", "ntwk"]).await;
    let t = me.json(&["new", "ntwk", "x"]).await;
    drop(k);
    let node = me.home().join("spare/1/node");
    std::fs::remove_file(node.join("events").join(format!("sha256:{}", text(&t["id"])))).unwrap();
    let o = me.cmd(&["ls"]).await;
    assert_eq!((o.status.code(), out(&o).as_str()), (Some(1), ""), "{o:?}");
    assert!(err(&o).contains(&*node.canonicalize().unwrap().to_string_lossy()), "{o:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_at_once_keep_stores_of_their_own() {
    let w = World::new();
    let me = w.me();
    let _k = me.keep().await;
    me.ok(&["project", "new", "ntwk"]).await;
    let t = me.json(&["new", "ntwk", "busy"]).await;
    let name = text(&t["name"]);

    let n = 4;
    for round in 0..2 {
        let mut all: Vec<_> = (0..n).map(|i| tokio::spawn(me.cmd(&["comment", name, &format!("{round} {i}")]))).collect();
        all.push(tokio::spawn(me.cmd(&["status", name, ["done", "closed"][round]])));
        for c in all {
            let o = c.await.unwrap();
            assert!(o.status.success(), "{o:?}");
        }
    }
    let whole = me.json(&["show", name]).await;
    let said: BTreeSet<&str> = whole["changes"].as_array().unwrap().iter().filter(|c| c["kind"] == "comment").map(|c| text(&c["text"])).collect();
    assert_eq!(said.len(), 2 * n);
    assert_eq!(whole["status"], "closed");

    // every store holds each of its events once: two nodes writing to one would each add it
    let stores: Vec<PathBuf> = std::fs::read_dir(me.home().join("spare")).unwrap().map(|d| d.unwrap().path().join("node")).collect();
    assert!((2..=n + 1).contains(&stores.len()), "used again by the next: {stores:?}");
    for s in stores.iter().chain([&me.home().join("keep/node")]) {
        let log = std::fs::read_to_string(s.join("log")).unwrap();
        let ids: Vec<&str> = log.lines().map(|l| l.split(' ').next().unwrap()).collect();
        assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len(), "{}", s.display());
    }
    // none of the commands is left in the peers folder, and a second keeper is refused
    assert_eq!(w.listed(), 1);
    let o = tokio::time::timeout(Duration::from_secs(60), async { tokio::task::spawn_blocking({ let mut c = me.command(&["keep"]); move || c.output().unwrap() }).await.unwrap() }).await.unwrap();
    assert!(!o.status.success() && err(&o).contains("in use"), "{o:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn someone_else_joins_with_their_own_keeper() {
    let w = World::new();
    let (me, them) = (w.me(), Someone { world: &w, name: "them" });
    let _mine = me.keep().await;
    let (p, theirs) = tokio::join!(me.json(&["project", "new", "shared"]), them.ok(&["me"]));
    let t = me.json(&["new", "shared", "ours"]).await;
    let (name, id) = (text(&t["name"]), text(&p["id"]));
    let mine = text(&p["author"]);

    // mine is up, but it isn't theirs
    assert_eq!(them.cmd(&["project", "new", "x"]).await.status.code(), Some(3));
    let _theirs = them.keep().await;
    me.ok(&["project", "add", "shared", &theirs]).await;
    assert!(them.ok(&["project", "join", id, mine]).await.starts_with("shared"));
    them.ok(&["comment", name, "hi"]).await;
    let o = them.cmd(&["status", name, "done"]).await;
    assert_eq!(o.status.code(), Some(1));
    assert!(err(&o).contains("only its reporter, its assignee, and the project's creator and managers"), "{o:?}");
    // the comment got to one of their nodes or mine, and from there to the other
    for _ in 0..50 {
        if me.json(&["show", name]).await["comments"] == 1 {
            break;
        }
    }
    me.ok(&["assign", name, &theirs[..8]]).await;
    for _ in 0..50 {
        if !them.json(&["ls", "--assignee", "me"]).await.as_array().unwrap().is_empty() {
            break;
        }
    }
    assert!(them.ok(&["status", name, "done"]).await.contains("done"));

    let gone = me.json(&["project", "remove", "shared", &theirs[..8]]).await;
    assert_eq!(gone["members"].as_array().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ticket_is_part_of_another_of_its_project() {
    let w = World::new();
    let me = w.me();
    let _k = me.keep().await;
    me.ok(&["project", "new", "ntwk"]).await;
    me.ok(&["project", "new", "other"]).await;
    let top = me.json(&["new", "ntwk", "the whole"]).await;
    assert_eq!(top["parent"], Value::Null);
    let (name, id) = (text(&top["name"]), text(&top["id"]));
    let a = me.json(&["new", "--parent", name, "ntwk", "a part", "its", "--parent", "is a word"]).await;
    assert_eq!((text(&a["parent"]), text(&a["body"])), (id, "its --parent is a word"));
    let b = me.json(&["new", "--parent", id, "ntwk", "another"]).await;
    let under = me.json(&["new", "--parent", text(&a["name"]), "ntwk", "a part of a part"]).await;

    // its own parts, not theirs
    let whole = me.json(&["show", name]).await;
    let ids = |v: &Value| v.as_array().unwrap().iter().map(|t| text(&t["id"]).to_string()).collect::<BTreeSet<_>>();
    let parts = BTreeSet::from([text(&a["id"]).to_string(), text(&b["id"]).to_string()]);
    assert_eq!(ids(&whole["children"]), parts);
    assert_eq!(ids(&me.json(&["ls", "--parent", name]).await), parts);
    assert!(ids(&me.json(&["show", text(&under["name"])]).await["children"]).is_empty());
    let (shown, part) = (me.ok(&["show", name]).await, me.ok(&["show", text(&a["name"])]).await);
    assert!(shown.contains("a part") && shown.contains("another") && !shown.contains("part of a part"), "{shown}");
    assert!(part.contains(&format!("part of {name}  the whole")), "{part}");

    let (o, l) = tokio::join!(me.cmd(&["new", "--parent", name, "other", "x"]), me.cmd(&["new", "--parent", "t-000000", "ntwk", "x"]));
    assert_eq!((o.status.code(), l.status.code()), (Some(1), Some(1)));
    assert!(err(&o).contains("a ticket's parent is in its own project"), "{o:?}");
    assert!(err(&l).contains("no ticket t-000000"), "{l:?}");
    assert_eq!(me.json(&["ls"]).await.as_array().unwrap().len(), 4, "neither was opened");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_runner_signs_what_its_agents_say_once_it_is_a_member() {
    let w = World::new();
    let me = w.me();
    let _k = me.keep().await;
    me.ok(&["project", "new", "ntwk"]).await;
    let t = me.json(&["new", "ntwk", "for an agent"]).await;
    let name = text(&t["name"]);

    // with no runner on this machine there's no key to sign with, and none is made
    let key = w.at("me/keys/ntwk-runner.key");
    let o = me.cmd(&["comment", "--as", "runner", name, "hi"]).await;
    assert_eq!(o.status.code(), Some(1));
    assert!(err(&o).contains("no runner's key here"), "{o:?}");
    assert!(!key.exists());

    // a runner's key, made here as someone's own is
    let other = Someone { world: &w, name: "runner" };
    let runner = other.ok(&["me"]).await;
    std::fs::copy(w.at("runner/keys/ntwk-me.key"), &key).unwrap();

    // it isn't a member: nothing is written, and it says what to run, which does it
    let o = me.cmd(&["comment", "--as", "runner", name, "hi"]).await;
    assert_eq!(o.status.code(), Some(1));
    let said = err(&o);
    let run = said.split('`').nth(1).unwrap_or_else(|| panic!("{said}"));
    let words: Vec<&str> = run.split(' ').collect();
    assert_eq!((&words[..3], words[4]), (&["ntwk-tickets", "project", "add"][..], runner.as_str()));
    me.ok(&words[1..]).await;

    me.ok(&["comment", "--as", "runner", name, "done, see", "--as", "the PR"]).await;
    me.ok(&["link", "--as", "runner", name, "https://example.com/pr/2"]).await;
    me.ok(&["comment", name, "thanks"]).await;
    let whole = me.json(&["show", name]).await;
    let changes: Vec<(&str, &str)> = whole["changes"].as_array().unwrap().iter().map(|c| (text(&c["author"]), text(&c["text"]))).collect();
    let mine = text(&whole["reporter"]);
    assert_eq!(changes, [(runner.as_str(), "done, see --as the PR"), (runner.as_str(), "https://example.com/pr/2"), (mine, "thanks")]);

    // a ticket it wasn't given isn't its to finish, and whose a ticket is stays a person's to say
    let (s, a) = tokio::join!(me.cmd(&["status", "--as", "runner", name, "done"]), me.cmd(&["assign", "--as", "runner", name, "me"]));
    assert_eq!((s.status.code(), a.status.code()), (Some(1), Some(2)));
    assert!(err(&s).contains("only its reporter, its assignee"), "{s:?}");
    assert_eq!(text(&me.json(&["show", name]).await["status"]), "open");
    // the one it was given is: the agent on it says when it's done, and the runner signs that
    me.ok(&["assign", name, &runner[..8]]).await;
    me.ok(&["status", "--as", "runner", name, "done"]).await;
    let whole = me.json(&["show", name]).await;
    let last = whole["changes"].as_array().unwrap().last().unwrap();
    assert_eq!((text(&whole["status"]), text(&last["author"]), text(&last["text"])), ("done", runner.as_str(), "done"));
}

impl Someone<'_> {
    /// A runner's key among theirs, made as someone's own is, and a member of a project: the key
    async fn runner_in(&self, project: &str) -> String {
        let other = Someone { world: self.world, name: "runner" };
        let runner = other.ok(&["me"]).await;
        std::fs::copy(self.world.at("runner/keys/ntwk-me.key"), self.world.at(self.name).join("keys/ntwk-runner.key")).unwrap();
        self.ok(&["project", "add", project, &runner]).await;
        runner
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_runner_opens_tickets_which_its_person_runs() {
    let w = World::new();
    let me = w.me();
    let _k = me.keep().await;
    me.ok(&["project", "new", "ntwk"]).await;
    let top = me.json(&["new", "ntwk", "the whole"]).await;
    let name = text(&top["name"]);
    let runner = me.runner_in("ntwk").await;
    me.ok(&["project", "new", "other"]).await;

    let t = me.json(&["new", "--as", "runner", "--parent", name, "ntwk", "a follow-up", "seen", "--as", "I went"]).await;
    let mine = text(&top["reporter"]);
    assert_eq!((text(&t["reporter"]), text(&t["owner"]), text(&t["parent"]), text(&t["body"])), (runner.as_str(), mine, text(&top["id"]), "seen --as I went"));
    assert_eq!(top["owner"], Value::Null, "one I opened is mine as its reporter");
    let follow = text(&t["name"]);
    let shown = me.ok(&["show", follow]).await;
    assert!(shown.contains(&format!("opened by {}, a runner of {}", &runner[..8], &mine[..8])), "{shown}");

    // a project the runner isn't in takes none from it, and it says what to run
    let o = me.cmd(&["new", "--as", "runner", "other", "x"]).await;
    assert_eq!(o.status.code(), Some(1));
    assert!(err(&o).contains("ntwk-tickets project add"), "{o:?}");

    // I hand it over and finish it, though I neither opened it nor am its assignee
    me.ok(&["assign", follow, &runner[..8]]).await;
    assert!(me.ok(&["status", follow, "done"]).await.contains("done"));
    let whole = me.json(&["show", follow]).await;
    assert!(whole["changes"].as_array().unwrap().iter().all(|c| c["author"] == mine), "{whole}");
}

/// A `gh` of the test's: it answers from a file for each PR's number, and fails for one that has none
struct Gh(PathBuf);

impl Gh {
    fn new(w: &World) -> Gh {
        use std::os::unix::fs::PermissionsExt;
        let dir = w.at("gh");
        std::fs::create_dir_all(&dir).unwrap();
        let script = format!("#!/bin/sh\ncat '{}'/pr-\"${{3##*/}}\" 2>/dev/null || {{ echo 'no such PR' >&2; exit 1; }}\n", dir.display());
        std::fs::write(dir.join("gh"), script).unwrap();
        std::fs::set_permissions(dir.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        Gh(dir)
    }

    fn pr(&self, n: u32, state: &str) {
        let by = if state == "MERGED" { serde_json::json!({"login": "someone"}) } else { Value::Null };
        std::fs::write(self.0.join(format!("pr-{n}")), serde_json::json!({"state": state, "mergedBy": by}).to_string()).unwrap();
    }

    async fn merged(&self, who: &Someone<'_>, args: &[&str]) -> Output {
        let mut all = vec!["merged", "--timeout", "300"];
        all.extend(args);
        let path = format!("{}:{}", self.0.display(), std::env::var("PATH").unwrap());
        let c = who.command(&all).env("PATH", path).spawn().unwrap();
        tokio::task::spawn_blocking(move || c.wait_with_output().unwrap()).await.unwrap()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ticket_is_done_once_its_prs_are_merged() {
    let w = World::new();
    let me = w.me();
    let _k = me.keep().await;
    me.ok(&["project", "new", "ntwk"]).await;
    let runner = me.runner_in("ntwk").await;
    let gh = Gh::new(&w);
    let pr = |n: u32| format!("https://github.com/o/r/pull/{n}");
    let t = me.json(&["new", "ntwk", "in two repos"]).await;
    let (name, mine) = (text(&t["name"]), text(&t["reporter"]));
    let other = me.json(&["new", "--as", "runner", "ntwk", "a runner's"]).await;
    let theirs = text(&other["name"]);
    me.ok(&["new", "ntwk", "with no PR"]).await;
    me.ok(&["link", "--as", "runner", name, &pr(1)]).await;
    me.ok(&["link", "--as", "runner", name, &format!("{}/files", pr(2))]).await;
    me.ok(&["link", name, "r@a-branch"]).await;
    me.ok(&["assign", name, &runner[..8]]).await;

    // one of its two is still open
    gh.pr(1, "MERGED");
    gh.pr(2, "OPEN");
    let o = gh.merged(&me, &["--json"]).await;
    assert_eq!((o.status.code(), out(&o).as_str()), (Some(0), "[]"), "{o:?}");
    assert!(err(&o).contains(name) && err(&o).contains(&pr(2)), "{o:?}");

    // both are; and one that can't be asked about doesn't keep that from it, but is said
    gh.pr(2, "MERGED");
    me.ok(&["link", "--as", "runner", theirs, &pr(3)]).await;
    let o = gh.merged(&me, &[]).await;
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(out(&o).starts_with(&format!("{name}  done")) && out(&o).lines().count() == 1, "{o:?}");
    assert!(err(&o).contains("no such PR") && err(&o).contains(&pr(3)), "{o:?}");
    let last = |v: &Value| v["changes"].as_array().unwrap().iter().rev().take(2).map(|c| ["kind", "text", "author"].map(|f| text(&c[f]).to_string())).collect::<Vec<_>>();
    let l = last(&me.json(&["show", name]).await);
    assert_eq!((l[0].clone(), l[1][0].as_str(), l[1][2].as_str()), (["status", "done", mine].map(String::from), "comment", mine));
    assert!(l[1][1].contains(&pr(1)) && l[1][1].contains(&pr(2)) && l[1][1].contains("merged by someone"), "{l:?}");

    // opened again, it's what comes after that counts
    me.ok(&["status", name, "open"]).await;
    gh.pr(3, "CLOSED");
    let o = gh.merged(&me, &["--json"]).await;
    assert_eq!((o.status.code(), out(&o).as_str()), (Some(0), "[]"), "neither the old PRs nor one closed unmerged: {o:?}");
    gh.pr(4, "MERGED");
    me.ok(&["link", name, &pr(4)]).await;
    // a runner's, too, with another PR after the one that came to nothing; asked for by name
    me.ok(&["link", "--as", "runner", theirs, &pr(4)]).await;
    let o = gh.merged(&me, &[theirs]).await;
    assert!(o.status.success() && out(&o).starts_with(&format!("{theirs}  done")) && out(&o).lines().count() == 1, "{o:?}");
    let o = gh.merged(&me, &["--project", "ntwk"]).await;
    assert!(o.status.success() && out(&o).starts_with(&format!("{name}  done")), "{o:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_coordinator_finishes_the_tickets_it_runs_once_merged() {
    let w = World::new();
    let me = w.me();
    let _k = me.keep().await;
    me.ok(&["project", "new", "ntwk"]).await;
    let coordinator = me.ok(&["me", "--as", "coordinator"]).await;
    me.ok(&["project", "add", "ntwk", &coordinator]).await;
    let gh = Gh::new(&w);
    gh.pr(1, "MERGED");
    let ours = me.json(&["new", "ntwk", "a person's"]).await;
    let its = me.json(&["new", "--as", "coordinator", "ntwk", "its own"]).await;
    let (ours, its) = (text(&ours["name"]), text(&its["name"]));
    for t in [ours, its] {
        me.ok(&["link", t, "https://github.com/o/r/pull/1"]).await;
    }

    // each finishes the ones they run, and leaves the other's
    let o = gh.merged(&me, &["--as", "coordinator"]).await;
    assert!(o.status.success() && out(&o).starts_with(&format!("{its}  done")) && out(&o).lines().count() == 1, "{o:?}");
    assert!(err(&o).contains(&format!("{ours} has its PRs merged")), "{o:?}");
    let whole = me.json(&["show", its]).await;
    let by: Vec<(&str, &str)> = whole["changes"].as_array().unwrap().iter().skip(1).map(|c| (text(&c["kind"]), text(&c["author"]))).collect();
    assert_eq!(by, [("comment", coordinator.as_str()), ("status", coordinator.as_str())]);
    let o = gh.merged(&me, &[]).await;
    assert!(o.status.success() && out(&o).starts_with(&format!("{ours}  done")) && out(&o).lines().count() == 1, "{o:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_coordinator_signs_every_command_with_a_key_of_its_own() {
    let w = World::new();
    let me = w.me();
    let _k = me.keep().await;
    let p = me.json(&["project", "new", "ntwk"]).await;
    let mine = text(&p["author"]);
    let ours = me.json(&["new", "ntwk", "a person's"]).await;
    let ours = text(&ours["name"]);

    // its key is made the first time it's asked for, and is the same from then on
    assert!(!w.at("me/keys/ntwk-coordinator.key").exists());
    let coordinator = me.ok(&["me", "--as", "coordinator"]).await;
    assert!(w.at("me/keys/ntwk-coordinator.key").exists());
    assert_ne!(coordinator, mine);
    assert_eq!((me.ok(&["me", "--as", "coordinator"]).await, me.ok(&["me"]).await), (coordinator.clone(), mine.to_string()));

    // it isn't a member: nothing is written, and it says what to run, which does it
    let o = me.cmd(&["new", "--as", "coordinator", "ntwk", "too early"]).await;
    assert_eq!(o.status.code(), Some(1));
    let said = err(&o);
    assert!(said.contains("the coordinator isn't a member of ntwk"), "{said}");
    let run: Vec<&str> = said.split('`').nth(1).unwrap_or_else(|| panic!("{said}")).split(' ').collect();
    assert_eq!((&run[..3], run[4]), (&["ntwk-tickets", "project", "add"][..], coordinator.as_str()));
    me.ok(&run[1..]).await;

    // a ticket of its own, from new to handed over. As a member, `me` is me, whoever signs
    let t = me.json(&["new", "--as", "coordinator", "ntwk", "its own"]).await;
    let name = text(&t["name"]);
    assert_eq!(text(&t["reporter"]), coordinator);
    me.ok(&["assign", "--as", "coordinator", name, &coordinator[..8]]).await;
    me.ok(&["status", "--as", "coordinator", name, "in-progress"]).await;
    me.ok(&["comment", "--as", "coordinator", name, "on it, --as said"]).await;
    me.ok(&["link", "--as", "coordinator", name, "https://example.com/pr/3"]).await;
    me.ok(&["comment", name, "thanks"]).await;
    let whole = me.json(&["show", "--as", "coordinator", name]).await;
    let changes: Vec<(&str, &str)> = whole["changes"].as_array().unwrap().iter().map(|c| (text(&c["author"]), text(&c["text"]))).collect();
    let its = coordinator.as_str();
    assert_eq!(changes, [(its, its), (its, "in-progress"), (its, "on it, --as said"), (its, "https://example.com/pr/3"), (mine, "thanks")]);
    let its_own = me.json(&["ls", "--assignee", its]).await;
    let my_own = me.json(&["ls", "--as", "coordinator", "--assignee", "me"]).await;
    assert_eq!((its_own.as_array().unwrap().len(), my_own.as_array().unwrap().len()), (1, 0));

    // I created the project, so I may run its tickets; it may run mine once I name it a manager
    me.ok(&["status", name, "done"]).await;
    let o = me.cmd(&["status", "--as", "coordinator", ours, "done"]).await;
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(err(&o).contains("only its reporter"), "{o:?}");
    let o = me.cmd(&["project", "manager", "--as", "coordinator", "ntwk", &coordinator]).await;
    assert!(err(&o).contains("only the project's creator"), "{o:?}");
    let p = me.json(&["project", "manager", "ntwk", &coordinator[..8]]).await;
    assert_eq!(p["managers"], serde_json::json!([coordinator]));
    let before = events(&me.home().join("keep/node"));
    assert!(me.ok(&["project", "manager", "ntwk", &coordinator]).await.contains(&format!("{coordinator}, a manager")));
    assert_eq!(events(&me.home().join("keep/node")), before, "it was one already");
    me.ok(&["status", "--as", "coordinator", ours, "in-progress"]).await;
    // and it gives me one of its own
    assert_eq!(text(&me.json(&["assign", "--as", "coordinator", name, "me"]).await["assignee"]), mine);

    // a project it starts has me in it: my nodes are who syncs it
    let q = me.json(&["project", "new", "--as", "coordinator", "side"]).await;
    let members: BTreeSet<&str> = q["members"].as_array().unwrap().iter().map(text).collect();
    assert_eq!((text(&q["author"]), members), (its, BTreeSet::from([its, mine])));
    me.ok(&["new", "side", "mine there"]).await;

    // members are its to add and remove, as any member's
    let other = "ab".repeat(32);
    assert_eq!(me.json(&["project", "add", "--as", "coordinator", "ntwk", &other]).await["members"].as_array().unwrap().len(), 3);
    assert_eq!(me.json(&["project", "remove", "--as", "coordinator", "ntwk", &other]).await["members"].as_array().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_key_is_added_to_every_project_at_once() {
    let w = World::new();
    let me = w.me();
    let _k = me.keep().await;
    for p in ["one", "two", "three"] {
        me.ok(&["project", "new", p]).await;
    }
    let key = me.ok(&["me", "--as", "coordinator"]).await;
    me.ok(&["project", "add", "two", &key]).await;
    let before = events(&me.home().join("keep/node"));
    let all = me.json(&["project", "add", "--all", &key]).await;
    let all = all.as_array().unwrap();
    assert_eq!(all.iter().map(|p| text(&p["name"])).collect::<Vec<_>>(), ["one", "three", "two"]);
    assert!(all.iter().all(|p| p["members"].as_array().unwrap().iter().any(|m| text(m) == key)));
    // where it was a member already nothing is written, and so nowhere the second time
    assert_eq!(events(&me.home().join("keep/node")), before + 2);
    me.ok(&["project", "add", "--all", &key]).await;
    assert_eq!(events(&me.home().join("keep/node")), before + 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ticket_is_planned_and_its_plan_reviewed() {
    let w = World::new();
    let me = w.me();
    let _k = me.keep().await;
    me.ok(&["project", "new", "ntwk"]).await;
    let runner = me.runner_in("ntwk").await;
    let (t, other) = tokio::join!(me.json(&["new", "ntwk", "Fix it"]), me.json(&["new", "ntwk", "another"]));
    let (name, other) = (text(&t["name"]), text(&other["name"]));
    assert_eq!((&t["plan"], &t["verdict"]), (&Value::Null, &Value::Null));

    let t = me.json(&["plan", "--as", "runner", "--target", "ntwk-tickets", "--target", "ntwk-agents", name, "first", "--this"]).await;
    let one = text(&t["plan"]).to_string();
    assert_eq!((one.len(), &t["verdict"], text(&t["status"])), (64, &Value::Null, "open"));
    assert!(me.ok(&["show", name]).await.contains(&format!("plan {} for ntwk-tickets, ntwk-agents: not reviewed yet", &one[..12])));

    // asked wrongly, or of a plan that isn't there: nothing is written
    let before = events(&me.home().join("keep/node"));
    let long = "n".repeat(65);
    let (a, b, c, d, e, f) = tokio::join!(
        me.cmd(&["review", name, &one, "fine"]),
        me.cmd(&["review", name, &one, "changes"]),
        me.cmd(&["plan", "--target", "~/work/ntwk", name, "x"]),
        me.cmd(&["review", other, &one, "approve"]),
        me.cmd(&["review", name, "000000", "approve"]),
        me.cmd(&["plan", "--target", &long, name, "x"])
    );
    assert_eq!([&a, &b, &c, &d, &e, &f].map(|o| o.status.code()), [Some(2), Some(2), Some(2), Some(1), Some(1), Some(2)]);
    assert!(err(&a).contains("approve, changes, ask") && err(&c).contains("a repo's name"), "{a:?} {c:?}");
    assert!(err(&f).contains("at most 64 letters"), "{f:?}");
    assert!(err(&d).contains("no plan") && err(&e).contains("no plan 000000"), "{d:?} {e:?}");
    assert_eq!(events(&me.home().join("keep/node")), before);

    let t = me.json(&["review", "--as", "runner", name, &one[..12], "changes", "name", "--the tests"]).await;
    assert_eq!((text(&t["plan"]), text(&t["verdict"])), (one.as_str(), "changes"));
    let t = me.json(&["review", name, &one, "approve"]).await;
    assert_eq!(text(&t["verdict"]), "approve");
    let t = me.json(&["review", name, &one, "changes", "on second thought"]).await;
    assert_eq!(text(&t["verdict"]), "approve", "only a newer plan ends that");
    let shown = me.ok(&["show", name]).await;
    let at = |x: String| shown.find(&x).unwrap_or_else(|| panic!("no {x:?} in {shown}"));
    let (id, mine) = (&one[..12], text(&t["reporter"]));
    let order = [
        format!("plan {id} for ntwk-tickets, ntwk-agents: approve"),
        format!("{} planned it, for ntwk-tickets, ntwk-agents, as {id}:\n  first --this", &runner[..8]),
        format!("{} reviewed the plan {id}: changes\n  name --the tests", &runner[..8]),
        format!("{} reviewed the plan {id}: approve", &mine[..8]),
    ]
    .map(at);
    assert!(order.is_sorted(), "{shown}");

    // a newer one is yet to be reviewed
    let t = me.json(&["plan", "--target", "ntwk-tickets", name, "second"]).await;
    assert!(text(&t["plan"]) != one && t["verdict"] == Value::Null, "{t}");
    let whole = me.json(&["show", name]).await;
    let changes: Vec<_> = whole["changes"].as_array().unwrap().iter().map(|c| (text(&c["kind"]), c["targets"].as_array().unwrap().len(), c["plan"].as_str(), c["verdict"].as_str())).collect();
    let one = Some(one.as_str());
    assert_eq!(changes, [("plan", 2, None, None), ("plan-review", 0, one, Some("changes")), ("plan-review", 0, one, Some("approve")), ("plan-review", 0, one, Some("changes")), ("plan", 1, None, None)]);
}

/// What `show --follow` prints, a line each, as it comes
fn lines(c: &mut Kill) -> std::sync::mpsc::Receiver<Value> {
    use std::io::BufRead;
    let out = std::io::BufReader::new(c.0.stdout.take().unwrap());
    let (to, from) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in out.lines().map_while(Result::ok) {
            if to.send(serde_json::from_str(&l).unwrap()).is_err() {
                return;
            }
        }
    });
    from
}

/// A program follows the tickets: it reads each as `show` has it, then whether that's all, then what changes. It's told
/// when no other node is left. What no one reads ends
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_program_follows_the_tickets() {
    let w = World::new();
    let me = w.me();
    let keeper = me.keep().await;
    me.ok(&["project", "new", "ntwk"]).await;
    let t = me.json(&["new", "ntwk", "Fix it"]).await;
    let id = text(&t["id"]);
    let mut following = Kill(me.command(&["show", "--follow", "--json"]).spawn().unwrap());
    let told = lines(&mut following);
    let wait = Duration::from_secs(60);
    let next = || {
        let mut l = told.recv_timeout(wait).unwrap();
        while l["in_step"] == false {
            l = told.recv_timeout(wait).unwrap();
        }
        l
    };
    assert_eq!(next()["id"], id);
    assert_eq!(next(), serde_json::json!({ "in_step": true }));
    me.ok(&["comment", id, "It was the timer."]).await;
    let (changed, mut shown) = (next(), me.json(&["show", id]).await);
    shown.as_object_mut().unwrap().remove("children");
    assert_eq!(changed, shown);

    drop(keeper);
    // (it may have said just before that it was)
    while told.recv_timeout(wait).unwrap() != serde_json::json!({ "in_step": false }) {}
    assert!(following.0.try_wait().unwrap().is_none(), "one may come back");

    let mut unread = Kill(me.command(&["show", "--follow", "--json"]).spawn().unwrap());
    drop(unread.0.stdout.take());
    let start = std::time::Instant::now();
    while unread.0.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < wait, "it goes on with no one to read it");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
