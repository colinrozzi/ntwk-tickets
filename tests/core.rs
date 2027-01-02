//! The app, between hosts: each a runtime with the root actor, and its node and core as children,
//! syncing over loopback.

mod accepts;
mod peers;
mod stalls;

use std::path::Path;
use std::time::Duration;

use ed25519_dalek::{Signer, SigningKey};
use ntwk_host::theater::pack_bridge::{Value, ValueType};
use ntwk_tickets::follow::Follower;
use ntwk_tickets::{App, Change, Options, Ticket};

struct Peer {
    core: App,
    home: tempfile::TempDir,
}

fn options(home: &Path, keys: &Path) -> Options {
    Options { home: home.to_path_buf(), keys: keys.to_path_buf(), sync: ntwk_syncer::free_address().unwrap(), peers_dir: None, signs: ntwk_tickets::Signs::Me }
}

/// An app, its keys in `keys`, listed nowhere
async fn peer(keys: &Path) -> Peer {
    let home = tempfile::tempdir().unwrap();
    let core = App::run(options(home.path(), keys)).await.unwrap();
    Peer { core, home }
}

/// Wait until this answers something (a core being started again doesn't, for a moment)
async fn until<T, F: std::future::Future<Output = Result<Option<T>, String>>>(what: &str, core: &App, f: impl Fn() -> F) -> T {
    for _ in 0..300 {
        if let Ok(Some(x)) = f().await {
            return x;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never: {what}\n{:?}\n{:?}", core.status().await, core.tickets().await);
}

/// Wait until a project is here, with this many members
async fn project(core: &App, id: &str, members: usize) {
    until(&format!("project {} with {members} members", &id[..8]), core, || async { Ok(core.projects().await?.into_iter().find(|p| p.here && p.id == id && p.members.len() == members)) }).await;
}

/// Wait until a ticket has this many changes: it, and them
async fn ticket(core: &App, id: &str, n: usize) -> (Ticket, Vec<Change>) {
    until(&format!("ticket {} with {n} changes", &id[..8]), core, || async {
        Ok(core.ticket(id).await?.filter(|(_, c)| c.len() >= n))
    })
    .await
}

/// A ticket as any node should have it: not what it goes by here
fn same(t: &(Ticket, Vec<Change>)) -> (Ticket, Vec<Change>) {
    (Ticket { name: String::new(), project: String::new(), ..t.0.clone() }, t.1.clone())
}

fn texts(c: &[Change]) -> Vec<&str> {
    c.iter().map(|c| c.text.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn my_nodes_agree_on_a_ticket_after_concurrent_changes() {
    let keys = tempfile::tempdir().unwrap();
    let (a, b) = tokio::join!(peer(keys.path()), peer(keys.path()));
    let p = a.core.start("ntwk", &[]).await.unwrap();
    project(&a.core, &p, 1).await;
    let t = a.core.open(&p, "Fix it", "It's broken.\n\nBadly.").await.unwrap();
    let (new, _) = ticket(&a.core, &t, 0).await;
    assert_eq!((new.status.as_str(), new.title.as_str(), new.body.as_str(), new.project.as_str()), ("open", "Fix it", "It's broken.\n\nBadly.", "ntwk"));
    assert_eq!((new.reporter.as_str(), new.assignee.as_ref()), (a.core.key(), None));
    assert_eq!(new.name, format!("t-{}", &t[..6]));

    // apart, each changes it: both statuses follow the ticket, at the same depth
    b.core.add_peer(a.core.listen()).await.unwrap();
    ticket(&b.core, &t, 0).await;
    for round in 0..3 {
        let n = ticket(&a.core, &t, round * 5).await.1.len();
        assert_eq!(ticket(&b.core, &t, n).await.1.len(), n);
        let (said_a, said_b) = (format!("a {round}"), format!("b {round}"));
        let (w, x, y, z) = tokio::join!(a.core.set_status(&t, "done"), b.core.set_status(&t, "in-progress"), a.core.comment(&t, &said_a), b.core.comment(&t, &said_b));
        for r in [w, x, y, z] {
            r.unwrap();
        }
        let (on_a, on_b) = (ticket(&a.core, &t, n + 4).await, ticket(&b.core, &t, n + 4).await);
        assert_eq!(same(&on_a), same(&on_b), "the same, in the same order");
        let last = on_a.1.iter().rev().find(|c| c.kind == "status").unwrap();
        assert_eq!(on_a.0.status, last.text, "the last status in that order is the ticket's");
        assert_eq!(on_a.0.comments, 2 * (round as u32 + 1));
        // and what comes next follows them all
        b.core.link(&t, "https://example.com/pr/1").await.unwrap();
        let after = ticket(&a.core, &t, n + 5).await.1.pop().unwrap();
        assert_eq!((after.kind.as_str(), after.depth), ("link", on_b.1.iter().map(|c| c.depth).max().unwrap() + 1));
    }
}

/// Each node writes what counts for itself, as it comes: the same, and only its own
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn my_nodes_each_write_what_counts() {
    let keys = tempfile::tempdir().unwrap();
    let (a, b) = tokio::join!(peer(keys.path()), peer(keys.path()));
    let p = a.core.start("ntwk", &[]).await.unwrap();
    project(&a.core, &p, 1).await;
    let t = a.core.open(&p, "Fix it", "").await.unwrap();
    b.core.add_peer(a.core.listen()).await.unwrap();
    ticket(&b.core, &t, 0).await;
    for round in 1..4 {
        let (x, y) = tokio::join!(a.core.comment(&t, "a"), b.core.comment(&t, "b"));
        x.and(y).unwrap();
        ticket(&a.core, &t, round * 2).await;
        ticket(&b.core, &t, round * 2).await;
    }
    let of = format!("sha256:{p}");
    let (on_a, on_b) = (accepts::accepts(a.home.path(), &of), accepts::accepts(b.home.path(), &of));
    assert_eq!(on_a.graph.len(), 8);
    assert_eq!(on_a.graph, on_b.graph);
    assert_ne!(on_a.producer, on_b.producer);
    // `accepts` has seen that there's one in each: neither was sent the other's
    assert!(!accepts::stored(a.home.path()).iter().any(|id| on_b.ids.contains(id)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_gets_their_project_and_may_say_but_not_run_its_tickets() {
    let (mine, theirs) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, c) = tokio::join!(peer(mine.path()), peer(theirs.path()));
    let (shared, private) = (a.core.start("shared", &[]).await.unwrap(), a.core.start("private", &[]).await.unwrap());
    project(&a.core, &shared, 1).await;
    project(&a.core, &private, 1).await;
    let t = a.core.open(&shared, "for both", "").await.unwrap();
    let secret = a.core.open(&private, "for me", "").await.unwrap();
    ticket(&a.core, &t, 0).await;
    ticket(&a.core, &secret, 0).await;

    // a stranger gets nothing
    c.core.join(&shared, a.core.key()).await.unwrap();
    c.core.add_peer(a.core.listen()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(c.core.tickets().await.unwrap().is_empty());
    assert!(a.core.assign(&t, c.core.key()).await.unwrap_err().contains("isn't a member"));

    // a member gets the project, its tickets, and no other
    a.core.add(&shared, c.core.key()).await.unwrap();
    project(&c.core, &shared, 2).await;
    ticket(&c.core, &t, 0).await;
    c.core.comment(&t, "hello").await.unwrap();
    c.core.link(&t, "agent/x").await.unwrap();
    assert_eq!(texts(&ticket(&a.core, &t, 2).await.1), ["hello", "agent/x"]);
    assert_eq!(c.core.projects().await.unwrap().len(), 1);
    assert_eq!(c.core.tickets().await.unwrap().len(), 1);
    assert!(c.core.changes(&secret).await.is_err());
    let events = std::fs::read_dir(c.home.path().join("node/events")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>();
    let stored = |id: &str| events.contains(&format!("sha256:{id}"));
    assert!(stored(&t) && !stored(&secret) && !stored(&private), "not even stored");

    // whose status isn't theirs to set, until it's given to them
    assert!(c.core.set_status(&t, "done").await.unwrap_err().contains("only its reporter"));
    assert!(c.core.assign(&t, c.core.key()).await.unwrap_err().contains("only its reporter"));
    a.core.assign(&t, c.core.key()).await.unwrap();
    ticket(&c.core, &t, 3).await;
    c.core.set_status(&t, "done").await.unwrap();
    assert_eq!(ticket(&a.core, &t, 4).await.0.status, "done");
    // they may open their own, too
    let own = c.core.open(&shared, "theirs", "").await.unwrap();
    assert_eq!(ticket(&a.core, &own, 0).await.0.reporter, c.core.key());
    // which is theirs to run, and mine as the project's creator; and any is, to one I name a manager
    a.core.set_status(&own, "closed").await.unwrap();
    assert_eq!(ticket(&c.core, &own, 1).await.0.status, "closed");
    assert!(c.core.manager(&shared, c.core.key()).await.unwrap_err().contains("only the project's creator"));
    let mine = a.core.open(&shared, "mine", "").await.unwrap();
    ticket(&c.core, &mine, 0).await;
    assert!(c.core.set_status(&mine, "done").await.unwrap_err().contains("only its reporter"));
    a.core.manager(&shared, c.core.key()).await.unwrap();
    until("a manager", &c.core, || async { Ok(c.core.projects().await?.into_iter().find(|p| p.managers == [c.core.key()])) }).await;
    c.core.set_status(&mine, "done").await.unwrap();
    assert_eq!(ticket(&a.core, &mine, 1).await.0.status, "done");

    // given to me at the moment they set its status: it's judged by what they'd seen, so it counts
    let (x, y) = tokio::join!(a.core.assign(&t, a.core.key()), c.core.set_status(&t, "closed"));
    x.unwrap();
    y.unwrap();
    let (on_a, on_c) = (ticket(&a.core, &t, 6).await, ticket(&c.core, &t, 6).await);
    assert_eq!(same(&on_a), same(&on_c));
    assert_eq!((on_a.0.status.as_str(), on_a.0.assignee.as_deref()), ("closed", Some(a.core.key())));

    // out again: they hear of it, and get and send nothing more, on the connection there was too
    a.core.remove(&shared, c.core.key()).await.unwrap();
    project(&c.core, &shared, 1).await;
    project(&a.core, &shared, 1).await;
    assert!(c.core.comment(&t, "still here").await.unwrap_err().contains("aren't a member"));
    a.core.comment(&t, "alone again").await.unwrap();
    let kept = ticket(&a.core, &t, 7).await;
    assert_eq!(kept.1[0].text, "hello", "what they said stays");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(c.core.changes(&t).await.unwrap().len(), 6);
    // the last one can't go
    assert!(a.core.remove(&shared, a.core.key()).await.unwrap_err().contains("last member"));
}

/// A keeper grants what examples/keep.toml says, so that has to cover the keys the node asks for, as
/// `spawn_root` does
#[test]
fn the_keepers_entry_grants_the_node_its_key() {
    let keys = |toml: &str| -> Vec<String> {
        let line = toml.lines().find_map(|l| l.strip_prefix("keys = [")).expect("no keys");
        line.trim_end_matches(']').split(',').map(|k| k.trim().trim_matches('"').to_string()).collect()
    };
    let granted = keys(include_str!("../examples/keep.toml"));
    for k in keys(ntwk_host::NODE_MANIFEST) {
        assert!(granted.contains(&k), "{k} isn't in {granted:?}");
    }
}

/// More events than a Theater mailbox holds (100), which come to a new node in one go. A node that tells
/// its core of each with a message of its own never gets past that
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_node_gets_a_long_history_at_once() {
    let keys = tempfile::tempdir().unwrap();
    let a = peer(keys.path()).await;
    let p = a.core.start("ntwk", &[]).await.unwrap();
    project(&a.core, &p, 1).await;
    let t = a.core.open(&p, "Long", "").await.unwrap();
    for n in 0..250 {
        a.core.comment(&t, &n.to_string()).await.unwrap();
    }
    let on_a = ticket(&a.core, &t, 250).await;

    let b = peer(keys.path()).await;
    b.core.add_peer(a.core.listen()).await.unwrap();
    assert_eq!(same(&ticket(&b.core, &t, 250).await), same(&on_a));
}

/// A node that syncs from nothing stores events as they come, so a ticket's changes may be stored
/// (and listed again on start) before its genesis, and that before its project's
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_store_with_events_before_their_genesis_shows_every_ticket_whole() {
    let keys = tempfile::tempdir().unwrap();
    let a = peer(keys.path()).await;
    let mut held = Vec::new();
    for name in ["one", "two"] {
        let p = a.core.start(name, &["ab".repeat(32)]).await.unwrap();
        project(&a.core, &p, 2).await;
        a.core.remove(&p, &"ab".repeat(32)).await.unwrap();
        project(&a.core, &p, 1).await;
        for title in ["x", "y"] {
            let t = a.core.open(&p, title, "body").await.unwrap();
            ticket(&a.core, &t, 0).await;
            a.core.set_status(&t, "in-progress").await.unwrap();
            ticket(&a.core, &t, 1).await;
            a.core.comment(&t, "said").await.unwrap();
            held.push(ticket(&a.core, &t, 2).await);
        }
    }

    // its node's events, logged the other way round: every genesis after what follows it
    let from = a.home.path().join("node");
    let copy = tempfile::tempdir().unwrap();
    let to = copy.path().join("node");
    std::fs::create_dir_all(to.join("events")).unwrap();
    for f in std::fs::read_dir(from.join("events")).unwrap() {
        let f = f.unwrap();
        std::fs::copy(f.path(), to.join("events").join(f.file_name())).unwrap();
    }
    let log = std::fs::read_to_string(from.join("log")).unwrap();
    // the projects' events, and an accept of each; each output's genesis; and the vouch
    assert_eq!(log.lines().count(), 2 * 2 * (2 + 2 * 3) + 2 + 1);
    let reversed: String = log.lines().rev().map(|l| format!("{l}\n")).collect();
    std::fs::write(to.join("log"), reversed).unwrap();

    // on its own, with no one to sync with
    let alone = App::run(options(copy.path(), keys.path())).await.unwrap();
    for t in &held {
        assert_eq!(&ticket(&alone, &t.0.id, 2).await, t);
    }
    assert_eq!(alone.projects().await.unwrap(), a.core.projects().await.unwrap());
}

/// The node says there's more, and the core can't read it: it would go on without those events, and no one would
/// know. So it ends, and the one that's started reads them all
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_core_that_cant_read_what_its_node_stored_is_started_again() {
    let keys = tempfile::tempdir().unwrap();
    let a = peer(keys.path()).await;
    let p = a.core.start("ntwk", &[]).await.unwrap();
    project(&a.core, &p, 1).await;
    let t = a.core.open(&p, "x", "").await.unwrap();
    let before = ticket(&a.core, &t, 0).await;

    let (old, core) = a.core.core().await.unwrap();
    let told = |message: &str| {
        let bytes = message.bytes().map(Value::U8).collect();
        ntwk_host::call(&core, "theater:simple/message-server-client.handle-send", vec![Value::List { elem_type: ValueType::U8, items: bytes }])
    };
    // not from its node: nothing to read
    told("hello").await.unwrap();
    assert_eq!(a.core.core().await.unwrap().0, old);
    // a watch the node can't answer for
    let _ = told("ntwk-stored w999").await;
    until("another core", &a.core, || async { Ok(a.core.core().await.ok().filter(|(id, _)| *id != old)) }).await;
    assert_eq!(ticket(&a.core, &t, 0).await, before);
}

/// An event its node has, and can't read: no core can have them all. The app says that it ended and where, and
/// never answers without it. Once it can be read again, so can the rest
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_app_whose_store_cant_be_read_answers_nothing() {
    let keys = tempfile::tempdir().unwrap();
    let Peer { core: a, home } = peer(keys.path()).await;
    let p = a.start("ntwk", &[]).await.unwrap();
    project(&a, &p, 1).await;
    let t = a.open(&p, "x", "").await.unwrap();
    let before = ticket(&a, &t, 0).await;
    drop(a);

    let (event, aside) = (home.path().join(format!("node/events/sha256:{t}")), home.path().join("aside"));
    std::fs::rename(&event, &aside).unwrap();
    let node = home.path().canonicalize().unwrap().join("node").to_string_lossy().to_string();
    let says = |why: &str| why.contains(&node);
    // it may end before it has answered who it is, or after
    let why = match App::run(options(home.path(), keys.path())).await {
        Err(e) => e,
        Ok(a) => {
            let (mut last, mut failed) = (String::new(), 0);
            for _ in 0..300 {
                match a.tickets().await {
                    Ok(_) => failed = 0,
                    Err(e) => {
                        assert!(says(&e), "{e}");
                        (last, failed) = (e, failed + 1)
                    }
                }
                if failed == 20 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert_eq!(failed, 20, "it still answers");
            last
        }
    };
    assert!(says(&why), "{why}");

    std::fs::rename(&aside, &event).unwrap();
    let a = App::run(options(home.path(), keys.path())).await.unwrap();
    assert_eq!(ticket(&a, &t, 0).await, before);
}

/// The core stops: the root starts another, which rebuilds the tickets from the node, takes the
/// same address, and syncs again
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stopped_core_is_started_again() {
    let keys = tempfile::tempdir().unwrap();
    let (a, b) = tokio::join!(peer(keys.path()), peer(keys.path()));
    let p = a.core.start("ntwk", &[]).await.unwrap();
    project(&a.core, &p, 1).await;
    let t = a.core.open(&p, "x", "").await.unwrap();
    ticket(&a.core, &t, 0).await;
    a.core.comment(&t, "before").await.unwrap();
    let before = ticket(&a.core, &t, 1).await;

    let (old, _) = a.core.core().await.unwrap();
    a.core.runtime().stop(old).await.unwrap();
    until("another core", &a.core, || async { Ok(a.core.core().await.ok().filter(|(id, _)| *id != old)) }).await;
    assert_eq!(ticket(&a.core, &t, 1).await, before, "rebuilt from the node");

    b.core.add_peer(a.core.listen()).await.unwrap();
    assert_eq!(ticket(&b.core, &t, 1).await, before);
    let said = a.core.comment(&t, "after").await.unwrap();
    until("the other node holds it", &a.core, || async { Ok(a.core.reached(&p, &said, None).await?.then_some(())) }).await;
    assert_eq!(texts(&b.core.changes(&t).await.unwrap()), ["before", "after"], "it's there once it's said to be");
    assert!(!a.core.reached(&p, &"0".repeat(64), None).await.unwrap());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!a.core.reached(&p, &"0".repeat(64), None).await.unwrap(), "what no one holds isn't");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_core_started_again_still_signs_as_the_coordinator() {
    let (keys, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let app = App::run(Options { signs: ntwk_tickets::Signs::Coordinator, ..options(home.path(), keys.path()) }).await.unwrap();
    assert_ne!(app.writer(), app.key());
    let p = app.start("ntwk", &[]).await.unwrap();
    project(&app, &p, 2).await;

    let (old, _) = app.core().await.unwrap();
    app.runtime().stop(old).await.unwrap();
    until("another core", &app, || async { Ok(app.core().await.ok().filter(|(id, _)| *id != old)) }).await;
    project(&app, &p, 2).await;
    let t = app.open(&p, "x", "").await.unwrap();
    assert_eq!(ticket(&app, &t, 0).await.0.reporter, app.writer());
}

/// Two nodes of mine sync with a third at once, as an app and a command beside a keeper's do: each gets
/// what the other says, through it. And one goes and comes back while the other stays
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_of_my_nodes_sync_with_a_third_at_once() {
    let keys = tempfile::tempdir().unwrap();
    let (k, a, b) = tokio::join!(peer(keys.path()), peer(keys.path()), peer(keys.path()));
    let p = k.core.start("ntwk", &[]).await.unwrap();
    project(&k.core, &p, 1).await;
    let t = k.core.open(&p, "x", "").await.unwrap();
    let (x, y) = tokio::join!(a.core.add_peer(k.core.listen()), b.core.add_peer(k.core.listen()));
    x.and(y).unwrap();
    ticket(&a.core, &t, 0).await;
    ticket(&b.core, &t, 0).await;
    a.core.comment(&t, "from a").await.unwrap();
    ticket(&b.core, &t, 1).await;
    b.core.comment(&t, "from b").await.unwrap();
    assert_eq!(texts(&ticket(&a.core, &t, 2).await.1), ["from a", "from b"]);

    let (old, _) = a.core.core().await.unwrap();
    a.core.runtime().stop(old).await.unwrap();
    b.core.comment(&t, "while a was away").await.unwrap();
    until("another core", &a.core, || async { Ok(a.core.core().await.ok().filter(|(id, _)| *id != old)) }).await;
    a.core.add_peer(k.core.listen()).await.unwrap();
    ticket(&a.core, &t, 3).await;
    a.core.comment(&t, "a again").await.unwrap();
    ticket(&b.core, &t, 4).await;
    b.core.comment(&t, "b still").await.unwrap();
    assert_eq!(texts(&ticket(&a.core, &t, 5).await.1), ["from a", "from b", "while a was away", "a again", "b still"]);
}

/// A node of mine that stops reading holds up no other of mine: another connects, gets everything, and is
/// heard. One whose ntwk is older is dropped first, which takes a little longer
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_node_that_stops_reading_holds_up_no_other() {
    for before in [false, true] {
        let keys = tempfile::tempdir().unwrap();
        let (k, b) = tokio::join!(peer(keys.path()), peer(keys.path()));
        let p = k.core.start("ntwk", &[]).await.unwrap();
        project(&k.core, &p, 1).await;
        // more than the sockets hold
        let mut t = String::new();
        for n in 0..7 {
            t = k.core.open(&p, &n.to_string(), &"x".repeat(900 << 10)).await.unwrap();
        }
        ticket(&k.core, &t, 0).await;
        let _stopped = stalls::stops_reading(keys.path(), k.core.listen(), before).await;
        b.core.add_peer(k.core.listen()).await.unwrap();
        until("all the tickets", &b.core, || async { Ok((b.core.tickets().await?.len() == 7).then_some(())) }).await;
        b.core.comment(&t, "heard").await.unwrap();
        ticket(&k.core, &t, 1).await;
    }
}

/// Look until something is told of, or it's no longer as this says: in step or not
async fn look(f: &mut Follower<'_>, in_step: bool) -> Vec<(Ticket, Vec<Change>)> {
    for _ in 0..300 {
        // a core being started again doesn't answer, for a moment
        if let Ok(l) = f.look().await {
            if l.in_step == in_step && (!in_step || !l.tickets.is_empty()) {
                return l.tickets;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never in step: {in_step}, with something new");
}

/// A follower is told of every ticket, and then of each that something happens to, whole, wherever that comes in the
/// order; of all again when its core is started again; and of nothing while no other node is up
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_follower_is_told_of_every_ticket_and_of_what_changes() {
    let keys = tempfile::tempdir().unwrap();
    let (a, b) = tokio::join!(peer(keys.path()), peer(keys.path()));
    let p = a.core.start("ntwk", &[]).await.unwrap();
    project(&a.core, &p, 1).await;
    let (t, other) = (a.core.open(&p, "x", "").await.unwrap(), a.core.open(&p, "y", "").await.unwrap());
    ticket(&a.core, &other, 0).await;
    let mut f = Follower::new(&b.core);
    assert!(look(&mut f, false).await.is_empty(), "no other node is up");
    b.core.add_peer(a.core.listen()).await.unwrap();
    let all = look(&mut f, true).await;
    let ids = |l: &[(Ticket, Vec<Change>)]| l.iter().map(|(t, _)| t.id.clone()).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids(&all), [t.clone(), other.clone()].into());
    assert!(all.iter().all(|(t, _)| t.name == format!("t-{}", &t.id[..6])));
    assert!(f.look().await.unwrap().tickets.is_empty(), "nothing is new");

    // another node's change: that ticket alone, as `ticket` has it
    a.core.comment(&t, "from a").await.unwrap();
    let told = look(&mut f, true).await;
    assert_eq!(told, [ticket(&b.core, &t, 1).await]);

    // each says something apart from the other, so one of the two comes before what the follower had told of already
    for n in 0..4 {
        let said = n.to_string();
        let (x, y) = tokio::join!(a.core.set_status(&t, "in-progress"), b.core.comment(&t, &said));
        x.and(y).unwrap();
        let mut told = look(&mut f, true).await;
        while told[0].1.len() < 3 + 2 * n {
            told = look(&mut f, true).await;
        }
        assert_eq!(told, [ticket(&a.core, &t, 3 + 2 * n).await]);
    }

    let (old, _) = b.core.core().await.unwrap();
    b.core.runtime().stop(old).await.unwrap();
    until("another core", &b.core, || async { Ok(b.core.core().await.ok().filter(|(id, _)| *id != old)) }).await;
    b.core.add_peer(a.core.listen()).await.unwrap();
    assert_eq!(ids(&look(&mut f, true).await), [t, other].into(), "all of them again");
}

/// Events may come between any two questions to the core, here as its node reads its store: a ticket is told of with its
/// project's name all the same, for it isn't told of again
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_follower_has_the_project_of_each_ticket_while_they_come() {
    let (keys, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let who = SigningKey::from_bytes(&[7; 32]);
    let key = format!("ed25519:{}", who.verifying_key().as_bytes().iter().map(|x| format!("{x:02x}")).collect::<String>());
    let node = home.path().join("node");
    std::fs::create_dir_all(node.join("events")).unwrap();
    let mut log = String::new();
    let mut write = |ntwk: Option<&str>, parents: &[String], body: String| {
        let text = ntwk_event::encode(ntwk, &key, parents, body.as_bytes()).unwrap();
        let id = ntwk_event::id_of(&text);
        std::fs::write(node.join("events").join(&id), [who.sign(ntwk_event::to_sign(&id).as_bytes()).to_bytes().as_slice(), &text].concat()).unwrap();
        log += &format!("{id} {} {key} {}\n", ntwk.unwrap_or("-"), parents.first().map_or("-", |p| p));
        id
    };
    for n in 0..MANY {
        let project = write(None, &[], format!("kind project\nname p{n}\n"));
        write(Some(&project), &[project.clone()], format!("kind ticket\ntitle {n}\n"));
    }
    std::fs::write(node.join("log"), log).unwrap();

    let b = App::run(options(home.path(), keys.path())).await.unwrap();
    let mut f = Follower::new(&b);
    // it answers at once while no other node is up, so it asks all the while
    while b.tickets().await.unwrap().len() < MANY {
        for _ in 0..5 {
            f.look().await.unwrap();
        }
    }
    let a = peer(keys.path()).await;
    b.add_peer(a.core.listen()).await.unwrap();
    let all = look(&mut f, true).await;
    let ids: Vec<&str> = all.iter().map(|(t, _)| t.project.as_str()).filter(|p| p.len() == 64).collect();
    assert!(all.len() == MANY && ids.is_empty(), "{} of {}: {ids:?}", ids.len(), all.len());
}

const MANY: usize = 300;

/// How many events come in the ntwk that's another app's
const BUSY: usize = 9;

/// A node of mine may offer a ntwk that's another app's, and one whose genesis never comes: a follower is in step all the
/// same, as what it asks is whether there's more to come
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_follower_is_in_step_beside_ntwks_that_are_no_projects() {
    let (keys, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // a fleet's genesis, in its node's store
    let who = SigningKey::from_bytes(&[7; 32]);
    let key = format!("ed25519:{}", who.verifying_key().as_bytes().iter().map(|x| format!("{x:02x}")).collect::<String>());
    let text = ntwk_event::encode(None, &key, &[], b"kind fleet\n").unwrap();
    let fleet = ntwk_event::id_of(&text);
    let mut events = vec![(fleet.clone(), format!("{fleet} - {key} -\n"), text)];
    for n in 0..BUSY {
        let after = events[n].0.clone();
        let text = ntwk_event::encode(Some(&fleet), &key, &[after.clone()], format!("kind said\nn {n}\n").as_bytes()).unwrap();
        let id = ntwk_event::id_of(&text);
        events.push((id.clone(), format!("{id} {fleet} {key} {after}\n"), text));
    }
    let store = |home: &Path, events: &[(String, String, Vec<u8>)]| {
        let node = home.join("node");
        std::fs::create_dir_all(node.join("events")).unwrap();
        for (id, _, text) in events {
            std::fs::write(node.join("events").join(id), [who.sign(ntwk_event::to_sign(id).as_bytes()).to_bytes().as_slice(), text].concat()).unwrap();
        }
        std::fs::write(node.join("log"), events.iter().map(|e| e.1.as_str()).collect::<String>()).unwrap();
    };
    store(home.path(), &events[..1]);

    let a = App::run(options(home.path(), keys.path())).await.unwrap();
    let b = peer(keys.path()).await;
    let p = a.start("ntwk", &[]).await.unwrap();
    project(&a, &p, 1).await;
    let t = a.open(&p, "x", "").await.unwrap();
    ticket(&a, &t, 0).await;
    let fleet = fleet.trim_start_matches("sha256:").to_string();
    a.join(&fleet, a.key()).await.unwrap();
    b.core.add_peer(a.listen()).await.unwrap();
    let mut f = Follower::new(&b.core);
    assert_eq!(look(&mut f, true).await[0].0.id, t);
    assert!(b.core.connected().await.unwrap()[0].projects.contains(&fleet), "it's offered all the same");
    assert_eq!(b.core.caught_up().await.unwrap(), Some(true), "nor does a command wait for it");

    // nor does it wait for that one to be quiet to tell of a ticket: here another event of it comes each second
    let mut feed = Vec::new();
    for n in 0..BUSY {
        let home = tempfile::tempdir().unwrap();
        store(home.path(), &events[..n + 2]);
        feed.push((App::run(options(home.path(), keys.path())).await.unwrap(), home));
    }
    let feeding = async {
        for (from, _) in &feed {
            a.add_peer(from.listen()).await.unwrap();
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    let telling = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        a.comment(&t, "while it's busy").await.unwrap();
        loop {
            let l = f.look().await.unwrap();
            assert!(l.in_step, "it waits for the other one");
            if let [(_, changes)] = &l.tickets[..] {
                break assert_eq!(changes.len(), 1);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::join!(feeding, telling);
    let last = b.home.path().join("node/events").join(&events[BUSY].0);
    until("the last of them", &b.core, || async { Ok(last.exists().then_some(())) }).await;

    let nobodys = "ab".repeat(32);
    a.join(&nobodys, a.key()).await.unwrap();
    let c = peer(keys.path()).await;
    c.core.add_peer(a.listen()).await.unwrap();
    assert_eq!(look(&mut Follower::new(&c.core), true).await[0].0.id, t);
    assert!(c.core.connected().await.unwrap()[0].projects.contains(&nobodys), "it's offered all the same");
}

/// Ask whether this has caught up, as soon as it's connected
async fn caught_up(core: &App) -> bool {
    for _ in 0..600 {
        if let Some(up) = core.caught_up().await.unwrap() {
            return up;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never connected")
}

/// A project of this many tickets, in a node's store: its bare id, and the tickets' store
fn tickets(n: usize) -> (String, peers::Store) {
    tickets_of("ntwk", n)
}

fn tickets_of(name: &str, n: usize) -> (String, peers::Store) {
    let mut store = peers::Store::new();
    let project = store.event(None, &[], &format!("kind project\nname {name}\n"));
    let mut last = project.clone();
    for i in 0..n {
        last = store.event(Some(&project), &[last], &format!("kind ticket\ntitle {i}\n"));
    }
    (project.trim_start_matches("sha256:").to_string(), store)
}

/// Two apps of mine, with the first so many events of this store: a keeper with all, and another. What `home` is for
/// must outlive them
async fn pair(keys: &Path, store: &peers::Store, has: usize) -> (Peer, Peer) {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    store.put(a.path(), store.len());
    store.put(b.path(), has);
    // one after the other, as the first makes the key
    let first = App::run(options(a.path(), keys)).await.unwrap();
    let second = App::run(options(b.path(), keys)).await.unwrap();
    (Peer { core: first, home: a }, Peer { core: second, home: b })
}

/// It hasn't caught up while something's still on its way, however quiet it is: here the other's bytes stop for two
/// seconds, in the middle
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quiet_is_not_taken_for_caught_up() {
    let keys = tempfile::tempdir().unwrap();
    let (_, store) = tickets(200);
    let (a, b) = pair(keys.path(), &store, 0).await;
    let how = peers::Between { holds: Some((40_000, Duration::from_secs(2))), ..Default::default() };
    b.core.add_peer(&peers::between(a.core.listen(), how).await).await.unwrap();
    assert!(caught_up(&b.core).await);
    assert_eq!(b.core.tickets().await.unwrap().len(), 200);
}

/// Nor is an answer that's late taken for that to a later question, before which it still had to ask for something:
/// here everything takes longer than it waits before it asks again
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_late_answer_is_not_taken_for_the_next() {
    let keys = tempfile::tempdir().unwrap();
    let (_, store) = tickets(200);
    let (a, b) = pair(keys.path(), &store, 200).await;
    // its own store first, so all that's missing is the last ticket
    until("its store", &b.core, || async { Ok((b.core.tickets().await?.len() == 199).then_some(())) }).await;
    let how = peers::Between { takes: Duration::from_millis(700), ..Default::default() };
    b.core.add_peer(&peers::between(a.core.listen(), how).await).await.unwrap();
    assert!(caught_up(&b.core).await);
    assert_eq!(b.core.tickets().await.unwrap().len(), 200);
}

/// One that stops answering holds it up for five seconds, and no longer
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_stops_answering_is_not_caught_up_with() {
    let keys = tempfile::tempdir().unwrap();
    let (_, store) = tickets(200);
    let (a, b) = pair(keys.path(), &store, 0).await;
    let how = peers::Between { holds: Some((40_000, Duration::MAX)), ..Default::default() };
    b.core.add_peer(&peers::between(a.core.listen(), how).await).await.unwrap();
    let start = tokio::time::Instant::now();
    assert!(!caught_up(&b.core).await);
    assert!(start.elapsed() >= Duration::from_secs(5) && b.core.connected().await.unwrap()[0].key == a.core.key());
    let there = b.core.tickets().await.unwrap().len();
    assert!(there < 200, "{there}");
}

/// One that's still dealing with what this one sent it, for longer than that, hasn't stopped: it says so as it goes
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_is_busy_with_what_it_was_sent_is_waited_for() {
    let (keys, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_, store) = tickets(400);
    store.put(home.path(), store.len());
    let a = peer(keys.path()).await;
    let b = App::run(options(home.path(), keys.path())).await.unwrap();
    until("its store", &b, || async { Ok((b.tickets().await?.len() == 400).then_some(())) }).await;
    let how = peers::Between { gets: Some(16 << 10), ..Default::default() };
    b.add_peer(&peers::between(a.core.listen(), how).await).await.unwrap();
    let start = tokio::time::Instant::now();
    assert!(caught_up(&b).await);
    assert!(start.elapsed() > Duration::from_secs(6), "it took {:?}", start.elapsed());
}

/// Others may go on writing, and faster than a question is answered: it has caught up with what there was. And beside one
/// that doesn't answer, it doesn't wait for good because of that
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn others_that_go_on_writing_hold_up_nothing() {
    let keys = tempfile::tempdir().unwrap();
    let (_, store) = tickets(20);
    let (a, b) = pair(keys.path(), &store, 0).await;
    until("its store", &a.core, || async { Ok((a.core.tickets().await?.len() == 20).then_some(())) }).await;
    let t = a.core.tickets().await.unwrap()[0].id.clone();
    let p = a.core.start("busy", &[]).await.unwrap();
    project(&a.core, &p, 1).await;
    let busy = a.core.open(&p, "x", "").await.unwrap();
    ticket(&a.core, &busy, 0).await;
    let writing = async {
        for n in 0.. {
            a.core.comment(&busy, &n.to_string()).await.unwrap();
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    };
    let asking = async {
        let slow = peers::Between { takes: Duration::from_millis(600), ..Default::default() };
        b.core.add_peer(&peers::between(a.core.listen(), slow).await).await.unwrap();
        assert!(caught_up(&b.core).await);
        assert!(b.core.ticket(&t).await.unwrap().is_some());
        let stops = peers::Between { holds: Some((400, Duration::MAX)), ..Default::default() };
        b.core.add_peer(&peers::between(a.core.listen(), stops).await).await.unwrap();
        let start = tokio::time::Instant::now();
        assert!(!caught_up(&b.core).await);
        assert!((30..40).contains(&start.elapsed().as_secs()), "it took {:?}", start.elapsed());
    };
    tokio::select! { _ = writing => {}, _ = asking => {} }
}

/// One that has yet to read its store doesn't say that it has nothing: it's asked until it has
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_reads_its_store_late_is_waited_for() {
    let (keys, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (project, store) = tickets(20);
    store.put(home.path(), store.len());
    let b = tempfile::tempdir().unwrap();
    store.put(b.path(), 20);
    let core = App::run(options(b.path(), keys.path())).await.unwrap();
    core.add_peer(&peers::reads_late(keys.path(), &project, home.path(), Duration::from_secs(3)).await).await.unwrap();
    assert!(caught_up(&core).await);
    assert_eq!(core.tickets().await.unwrap().len(), 20);
}

/// A question isn't taken for an answer, so two that ask each other are both told
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_that_ask_each_other_both_catch_up() {
    let keys = tempfile::tempdir().unwrap();
    let (_, store) = tickets(200);
    let (a, b) = pair(keys.path(), &store, 100).await;
    for takes in [0, 200] {
        let how = peers::Between { takes: Duration::from_millis(takes), ..Default::default() };
        b.core.add_peer(&peers::between(a.core.listen(), how).await).await.unwrap();
        for _ in 0..3 {
            assert_eq!(tokio::join!(caught_up(&a.core), caught_up(&b.core)), (true, true));
            assert_eq!(b.core.tickets().await.unwrap().len(), 200);
        }
    }
}

/// What its node took from the other isn't here until the rules have read it, which is after all the node had before:
/// here another project, a long one. The other says at once that there's no more
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_the_rules_have_yet_to_read_has_not_come() {
    let keys = tempfile::tempdir().unwrap();
    let (home, others) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (project, short) = tickets_of("other", 5);
    short.put(others.path(), short.len());
    let mine = short.then(5, tickets(2000).1);
    mine.put(home.path(), mine.len());
    let b = App::run(options(home.path(), keys.path())).await.unwrap();
    b.add_peer(&peers::reads_late(keys.path(), &project, others.path(), Duration::ZERO).await).await.unwrap();
    assert!(caught_up(&b).await);
    assert_eq!(b.tickets().await.unwrap().iter().filter(|t| t.project == "other").count(), 5);
}

/// A home with a long history connects while it still reads it, and so takes much of it from the other again. It has
/// caught up only once its rules have read all that, with the one event that the other has more
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_home_that_still_reads_its_store_has_not_caught_up() {
    let keys = tempfile::tempdir().unwrap();
    let (_, store) = tickets(1000);
    let (a, first) = pair(keys.path(), &store, 0).await;
    until("the other's store", &a.core, || async { Ok((a.core.tickets().await?.len() == 1000).then_some(())) }).await;
    drop(first);
    for _ in 0..3 {
        let home = tempfile::tempdir().unwrap();
        store.put(home.path(), 1000);
        let b = App::run(options(home.path(), keys.path())).await.unwrap();
        b.add_peer(a.core.listen()).await.unwrap();
        for _ in 0..3 {
            assert!(caught_up(&b).await);
            assert_eq!(b.tickets().await.unwrap().len(), 1000);
        }
    }
}
