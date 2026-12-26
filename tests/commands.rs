//! The one-shot commands, as a script runs them: the built binary, a process each, against a
//! keeper that's one too. Everything they'd share with yours (homes, keys, the peers folder) is in a
//! folder of the test's.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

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

fn events(node: &Path) -> usize {
    std::fs::read_to_string(node.join("log")).map_or(0, |l| l.lines().count())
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
    assert_eq!((l.status.code(), out(&l).as_str()), (Some(0), "[]"));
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
    let stores = std::fs::read_dir(me.home().join("spare")).unwrap();
    assert_eq!(stores.map(|d| events(&d.unwrap().path().join("node"))).max(), Some(2));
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
    assert!(err(&o).contains("only its reporter and its assignee"), "{o:?}");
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

    // a ticket's status and whose it is stay a person's
    let (s, a) = tokio::join!(me.cmd(&["status", "--as", "runner", name, "done"]), me.cmd(&["assign", "--as", "runner", name, "me"]));
    assert_eq!((s.status.code(), a.status.code()), (Some(2), Some(2)));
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

    // who may change a ticket is as it was: neither may change the other's
    let (a, b) = tokio::join!(me.cmd(&["status", name, "done"]), me.cmd(&["status", "--as", "coordinator", ours, "done"]));
    for o in [a, b] {
        assert_eq!(o.status.code(), Some(1), "{o:?}");
        assert!(err(&o).contains("only its reporter"), "{o:?}");
    }

    // but it can give me one of its own, and then I may
    assert_eq!(text(&me.json(&["assign", "--as", "coordinator", name, "me"]).await["assignee"]), mine);
    me.ok(&["status", name, "done"]).await;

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
