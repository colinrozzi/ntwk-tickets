//! What counts, whoever wrote it: stores of events signed here, as a node that doesn't refuse what
//! ntwk-tickets does could write them, read by an app on its own.

mod accepts;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use accepts::{accepts, nearest, stored, Accepts};

use ed25519_dalek::{Signer, SigningKey};
use ntwk_event::{encode, hex_of_id, id_of, to_sign};
use ntwk_tickets::{App, Change, Options, Project, Ticket};

struct Who(SigningKey);

impl Who {
    fn new(seed: u8) -> Who {
        Who(SigningKey::from_bytes(&[seed; 32]))
    }

    /// Bare, as an app says it
    fn hex(&self) -> String {
        self.0.verifying_key().as_bytes().iter().map(|x| format!("{x:02x}")).collect()
    }

    /// As events name it
    fn key(&self) -> String {
        format!("ed25519:{}", self.hex())
    }
}

/// The events of a store, in the order written: each its id, its line of the log, and its file
#[derive(Default)]
struct Store(Vec<(String, String, Vec<u8>)>);

impl Store {
    /// Write an event of a ntwk, or, with none, a genesis: answers its id
    fn write(&mut self, who: &Who, ntwk: &str, parents: &[&str], body: &str) -> String {
        let parents: Vec<String> = parents.iter().map(|p| p.to_string()).collect();
        let ntwk = Some(ntwk).filter(|n| !n.is_empty());
        let text = encode(ntwk, &who.key(), &parents, body.as_bytes()).unwrap();
        let id = id_of(&text);
        let file = [who.0.sign(to_sign(&id).as_bytes()).to_bytes().as_slice(), &text].concat();
        let after = if parents.is_empty() { "-".to_string() } else { parents.join(",") };
        self.0.push((id.clone(), format!("{id} {} {} {after}\n", ntwk.unwrap_or("-"), who.key()), file));
        id
    }

    async fn run(&self, home: &Path, order: &[usize]) -> App {
        let node = home.join("node");
        std::fs::create_dir_all(node.join("events")).unwrap();
        for (id, _, file) in &self.0 {
            std::fs::write(node.join("events").join(id), file).unwrap();
        }
        std::fs::write(node.join("log"), order.iter().map(|i| self.0[*i].1.as_str()).collect::<String>()).unwrap();
        App::run(Options { home: home.into(), keys: home.join("keys"), sync: ntwk_syncer::free_address().unwrap(), peers_dir: None, signs: ntwk_tickets::Signs::Me }).await.unwrap()
    }

    /// What an app makes of these, once it has read them all: the same whatever order they came in, and so
    /// is what it writes that it accepts
    async fn read(&self) -> (Project, Vec<(Ticket, Vec<Change>)>) {
        let (project, tickets, _) = self.read_with(None).await;
        (project, tickets)
    }

    /// The same, and what each app wrote. With `node`, all are one node: with these keys, a folder, and the
    /// name of its own
    async fn read_with(&self, node: Option<(&Path, &str)>) -> (Project, Vec<(Ticket, Vec<Change>)>, Vec<Accepts>) {
        let n = self.0.len();
        let written: Vec<usize> = (0..n).collect();
        // every other one first, and those last to first: most come before what they follow
        let mixed = written.iter().rev().filter(|i| *i % 2 == 0).chain(written.iter().filter(|i| *i % 2 == 1)).copied().collect();
        let (mut all, mut wrote) = (Vec::new(), Vec::new());
        for order in [written.clone(), written.into_iter().rev().collect(), mixed] {
            let home = tempfile::tempdir().unwrap();
            if let Some((keys, key)) = node {
                std::os::unix::fs::symlink(keys, home.path().join("keys")).unwrap();
                std::fs::create_dir(home.path().join("node")).unwrap();
                std::fs::write(home.path().join("node/key"), key).unwrap();
            }
            let app = self.run(home.path(), &order).await;
            let mut last = None;
            for _ in 0..100 {
                let project = app.projects().await.unwrap().into_iter().find(|p| p.here);
                let mut tickets = Vec::new();
                for t in app.tickets().await.unwrap() {
                    tickets.push(app.ticket(&t.id).await.unwrap().unwrap());
                }
                tickets.sort_by(|x, y| x.0.title.cmp(&y.0.title));
                let now = Some((project, tickets));
                if now == last && now.as_ref().unwrap().0.is_some() {
                    break;
                }
                last = now;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            let (project, tickets) = last.unwrap();
            let project = project.expect("the project");
            let accepts = accepts(home.path(), &format!("sha256:{}", project.id));
            let counted: BTreeSet<&String> = accepts.graph.keys().collect();
            for (event, follows) in &accepts.graph {
                assert_eq!(*follows, nearest(home.path(), event, &counted), "what {event} follows");
            }
            for id in tickets.iter().flat_map(|(t, c)| c.iter().map(|c| &c.id).chain([&t.id])) {
                assert!(counted.contains(&format!("sha256:{id}")), "{id} counts");
            }
            wrote.push(accepts);
            all.push((project, tickets));
        }
        assert!(all.iter().all(|x| *x == all[0]), "whatever order they came in: {all:#?}");
        assert!(wrote.iter().all(|x| x.graph == wrote[0].graph), "and what counts: {wrote:#?}");
        let (project, tickets) = all.pop().unwrap();
        (project, tickets, wrote)
    }
}

fn project(members: &[&Who]) -> String {
    format!("kind project\nname p\n{}nonce 1\n", members.iter().map(|m| format!("member {}\n", m.key())).collect::<String>())
}

fn of(kind: &str, who: &Who) -> String {
    format!("kind {kind}\nkey {}\n", who.key())
}

fn ticket(title: &str) -> String {
    format!("kind ticket\ntitle {title}\nnonce 1\n\n")
}

fn status(t: &str, status: &str) -> String {
    format!("kind status\nticket {t}\nstatus {status}\n")
}

fn assign(t: &str, to: &Who) -> String {
    format!("kind assign\nticket {t}\nkey {}\n", to.key())
}

fn comment(t: &str, said: &str) -> String {
    format!("kind comment\nticket {t}\n\n{said}")
}

fn texts(c: &[Change]) -> Vec<&str> {
    c.iter().map(|c| c.text.as_str()).collect()
}

fn sorted(who: &[&Who]) -> Vec<String> {
    let mut keys: Vec<String> = who.iter().map(|w| w.hex()).collect();
    keys.sort();
    keys
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_its_author_might_not_write_does_not_count() {
    let (me, member, outsider) = (Who::new(1), Who::new(2), Who::new(3));
    let mut s = Store::default();
    let p = s.write(&me, "", &[], &project(&[&member]));
    s.write(&outsider, &p, &[&p], &of("add", &outsider));
    s.write(&outsider, &p, &[&p], &ticket("spam"));
    let t = s.write(&me, &p, &[&p], &ticket("t"));
    let c = s.write(&member, &p, &[&t], &comment(&t, "fine"));
    // a member who may not run it, and takes it for themselves
    let x = s.write(&member, &p, &[&c], &status(&t, "closed"));
    let x = s.write(&member, &p, &[&x], &assign(&t, &member));
    let x = s.write(&member, &p, &[&x], &status(&t, "done"));
    // no member
    let x = s.write(&outsider, &p, &[&x], &comment(&t, "buy now"));
    // no such status, no such kind, a second genesis, nothing said
    let x = s.write(&me, &p, &[&x], &status(&t, "finished"));
    let x = s.write(&me, &p, &[&x], &format!("kind rename\nticket {t}\ntitle u\n"));
    let x = s.write(&me, &p, &[&x], &project(&[&outsider]));
    let x = s.write(&me, &p, &[&x], &comment(&t, " "));
    // a ticket its author hadn't seen, and none
    s.write(&member, &p, &[&p], &comment(&t, "out of the blue"));
    s.write(&member, &p, &[&x], &comment(&p, "on the project"));
    // what follows all those is fine
    s.write(&member, &p, &[&x], &comment(&t, "still here"));

    let (project, tickets) = s.read().await;
    assert_eq!((project.author, project.members), (me.hex(), sorted(&[&me, &member])));
    assert_eq!(tickets.len(), 1, "not the outsider's");
    let (ticket, changes) = &tickets[0];
    assert_eq!((ticket.status.as_str(), ticket.assignee.as_ref(), ticket.comments), ("open", None, 2));
    assert_eq!(texts(changes), ["fine", "still here"]);
    // as deep as what counts makes it: it follows the first comment, by way of ones that don't
    assert_eq!(changes.iter().map(|c| c.depth).collect::<Vec<_>>(), [2, 3]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_may_is_judged_by_what_they_had_seen() {
    let (me, a, b, c) = (Who::new(1), Who::new(2), Who::new(3), Who::new(4));
    let mut s = Store::default();
    let p = s.write(&me, "", &[], &project(&[&a, &b]));

    // many of the same, as which of two concurrent events is first is by their ids
    let mut want = Vec::new();
    for n in 0..6 {
        let t = s.write(&b, &p, &[&p], &ticket(&n.to_string()));
        let to_a = s.write(&b, &p, &[&t], &assign(&t, &a));
        // it goes from a to b, as a sets its status
        let to_b = s.write(&b, &p, &[&to_a], &assign(&t, &b));
        let by_a = s.write(&a, &p, &[&to_a], &status(&t, "in-progress"));
        // after which it isn't a's
        let late = s.write(&a, &p, &[&to_b, &by_a], &status(&t, "closed"));
        if n % 2 == 0 {
            want.push((n.to_string(), "in-progress"));
        } else {
            s.write(&b, &p, &[&late], &status(&t, "done"));
            want.push((n.to_string(), "done"));
        }
    }

    // I remove a, as a adds c and opens a ticket: they had the right to, so it all counts
    let t = s.write(&a, &p, &[&p], &ticket("a's"));
    let out = s.write(&me, &p, &[&t], &of("remove", &a));
    let add = s.write(&a, &p, &[&t], &of("add", &c));
    let said = s.write(&a, &p, &[&add], &comment(&t, "at that moment"));
    // but a, who has seen it, may do nothing more, on their own ticket either
    let x = s.write(&a, &p, &[&out, &said], &of("remove", &b));
    let x = s.write(&a, &p, &[&x], &comment(&t, "let me in"));
    let x = s.write(&a, &p, &[&x], &status(&t, "closed"));
    // until they're a member again, which takes back nothing that didn't count
    let back = s.write(&b, &p, &[&x], &of("add", &a));
    s.write(&a, &p, &[&back], &comment(&t, "back"));

    let (project, tickets) = s.read().await;
    assert_eq!(project.members, sorted(&[&me, &a, &b, &c]));
    assert_eq!(tickets[..6].iter().map(|(t, _)| (t.title.clone(), t.status.as_str())).collect::<Vec<_>>(), want);
    assert!(tickets[..6].iter().all(|(t, _)| t.assignee == Some(b.hex())));
    assert_eq!((tickets[6].0.status.as_str(), texts(&tickets[6].1)), ("open", vec!["at that moment", "back"]), "what they said stays");
}

/// Being made a member later doesn't make what was written before count: it isn't judged again
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_event_counts_only_after_what_made_its_author_a_member() {
    let (me, late, stranger) = (Who::new(1), Who::new(2), Who::new(3));
    let mut s = Store::default();
    let p = s.write(&me, "", &[], &project(&[]));
    let t = s.write(&me, &p, &[&p], &ticket("t"));
    let early = s.write(&late, &p, &[&t], &comment(&t, "too early"));
    let given = s.write(&me, &p, &[&t], &assign(&t, &late));
    let add = s.write(&me, &p, &[&t], &of("add", &late));
    // it had been signed by now, but doesn't say its author knew
    let beside = s.write(&late, &p, &[&t], &comment(&t, "beside it"));
    let x = s.write(&late, &p, &[&early, &given, &beside, &add], &comment(&t, "now"));
    // it was given to no member, so it isn't theirs; nor the stranger's, now
    let x = s.write(&late, &p, &[&x], &status(&t, "closed"));
    let x = s.write(&me, &p, &[&x], &assign(&t, &stranger));
    s.write(&stranger, &p, &[&x], &status(&t, "closed"));

    let (_, tickets) = s.read().await;
    let (ticket, changes) = &tickets[0];
    assert_eq!((ticket.status.as_str(), ticket.assignee.as_ref()), ("open", None));
    assert_eq!(texts(changes), ["now"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ticket_is_run_by_its_reporter_its_assignee_the_creator_and_managers() {
    let (creator, reporter, manager, member, runner) = (Who::new(1), Who::new(2), Who::new(3), Who::new(4), Who::new(5));
    let mut s = Store::default();
    let p = s.write(&creator, "", &[], &project(&[&reporter, &manager, &member, &runner]));
    let t = s.write(&reporter, &p, &[&p], &ticket("t"));
    let mut last = t.clone();
    let mut then = |who: &Who, body: String| last = s.write(who, &p, &[&last], &body);
    then(&reporter, status(&t, "in-progress"));
    then(&creator, status(&t, "done"));
    // not yet; nor does anyone but the creator name one, or the creator someone who's no member
    then(&manager, status(&t, "closed"));
    then(&manager, of("manager", &manager));
    then(&member, of("manager", &manager));
    then(&manager, status(&t, "closed"));
    then(&creator, of("manager", &Who::new(9)));
    then(&creator, of("manager", &manager));
    then(&manager, status(&t, "open"));
    then(&manager, assign(&t, &member));
    then(&member, status(&t, "in-progress"));
    // a manager names no other
    then(&manager, of("manager", &reporter));
    // out and in again: a member, and no manager
    then(&member, of("remove", &manager));
    then(&member, of("add", &manager));
    then(&manager, status(&t, "closed"));

    // one a runner opened says whose it is, which gives them nothing, whenever it's said
    let r = s.write(&runner, &p, &[&last], &format!("kind ticket\nowner {}\ntitle u\nnonce 1\n\n", manager.key()));
    let x = s.write(&manager, &p, &[&r], &status(&r, "closed"));
    s.write(&manager, &p, &[&x], &format!("kind status\nticket {r}\nowner {}\nstatus closed\n", manager.key()));

    let (project, tickets) = s.read().await;
    assert!(project.managers.is_empty() && project.members.contains(&manager.hex()));
    assert_eq!(texts(&tickets[0].1), ["in-progress", "done", "open", &member.hex(), "in-progress"]);
    let (u, changes) = &tickets[1];
    assert_eq!((u.owner.as_ref(), &u.reporter, u.status.as_str(), changes.len()), (Some(&manager.hex()), &runner.hex(), "open", 0));
}

/// A ticket's parent-ticket says where it belongs, and no more
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_parent_ticket_is_kept_as_it_was_written_and_never_costs_a_ticket() {
    let me = Who::new(1);
    let mut s = Store::default();
    let p = s.write(&me, "", &[], &project(&[]));
    let top = s.write(&me, &p, &[&p], &ticket("a"));
    let gone = format!("sha256:{}", "ab".repeat(32));
    s.write(&me, &p, &[&top], &format!("kind ticket\nparent-ticket {top}\ntitle b\nnonce 1\n\nparent-ticket {gone}"));
    s.write(&me, &p, &[&p], &format!("kind ticket\nparent-ticket {gone}\ntitle c\nnonce 1\n\n"));
    s.write(&me, &p, &[&p], "kind ticket\nparent-ticket a ticket\ntitle d\nnonce 1\n\n");
    // what follows a ticket doesn't move it
    s.write(&me, &p, &[&top], &format!("kind comment\nticket {top}\nparent-ticket {gone}\n\nhello"));

    let (_, tickets) = s.read().await;
    let parents: Vec<(&str, Option<&str>)> = tickets.iter().map(|(t, _)| (t.title.as_str(), t.parent.as_deref())).collect();
    assert_eq!(parents, [("a", None), ("b", hex_of_id(&top)), ("c", hex_of_id(&gone)), ("d", None)]);
}

/// An event waits for every parent it names, so one that names what isn't in its project, or was
/// never sent, counts on no node, and holds back only what follows it
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_event_waits_for_its_parents() {
    let me = Who::new(1);
    let mut s = Store::default();
    let p = s.write(&me, "", &[], &project(&[]));
    // another ntwk, which is here, and is no project
    let other = s.write(&me, "", &[], "kind chat\nnonce 1\n");
    let t = s.write(&me, &p, &[&p], &ticket("t"));
    let x = s.write(&me, &p, &[&t, &other], &comment(&t, "from elsewhere"));
    s.write(&me, &p, &[&x], &comment(&t, "after it"));
    let lost = Store::default().write(&me, &p, &[&t], &comment(&t, "lost"));
    s.write(&me, &p, &[&lost], &comment(&t, "after one that's lost"));
    s.write(&me, &p, &[&t], &comment(&t, "fine"));

    let (_, tickets) = s.read().await;
    assert_eq!(texts(&tickets[0].1), ["fine"]);
}

/// What counts is written as a ntwk of the node's own: an accept for each event that does, which follows the
/// accepts of what that follows
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_accept_follows_the_nearest_accepted_ancestors() {
    let (me, member, outsider) = (Who::new(1), Who::new(2), Who::new(3));
    let mut s = Store::default();
    let p = s.write(&me, "", &[], &project(&[&member]));
    let t = s.write(&me, &p, &[&p], &ticket("t"));
    let one = s.write(&me, &p, &[&t], &comment(&t, "one"));
    let two = s.write(&member, &p, &[&t], &comment(&t, "two"));
    // rejected: one after another, one that joins two, and one that follows only the genesis
    let x = s.write(&outsider, &p, &[&one], &comment(&t, "x"));
    let y = s.write(&outsider, &p, &[&x], &comment(&t, "y"));
    let z = s.write(&outsider, &p, &[&y, &two], &comment(&t, "z"));
    let w = s.write(&outsider, &p, &[&p], &comment(&t, "w"));
    let after_y = s.write(&me, &p, &[&y], &comment(&t, "after y"));
    let after_z = s.write(&me, &p, &[&z], &comment(&t, "after z"));
    let after_w = s.write(&me, &p, &[&w], &ticket("after w"));
    let after_both = s.write(&me, &p, &[&z, &after_y], &comment(&t, "after z and one that counts"));

    let set = |of: &[&String]| of.iter().map(|x| x.to_string()).collect::<BTreeSet<String>>();
    let want = BTreeMap::from([
        (p.clone(), set(&[])),
        (t.clone(), set(&[&p])),
        (one.clone(), set(&[&t])),
        (two.clone(), set(&[&t])),
        (after_y.clone(), set(&[&one])),
        (after_z, set(&[&one, &two])),
        (after_w, set(&[&p])),
        (after_both, set(&[&one, &two, &after_y])),
    ]);
    let (.., wrote) = s.read_with(None).await;
    assert!(wrote.iter().all(|a| a.graph == want), "{wrote:#?}\nwant {want:#?}");
    // three nodes: the same, each in a ntwk of its own
    assert_eq!(wrote.iter().map(|a| &a.producer).collect::<BTreeSet<_>>().len(), 3);
    assert!(wrote[0].ids.is_disjoint(&wrote[1].ids) && wrote[1].ids.is_disjoint(&wrote[2].ids));
}

/// Nothing in an output is of its own time: a store from before there was one gets it when an app starts,
/// and gets the same one again, whatever's missing of it
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_store_gets_the_same_output_whenever_it_is_written() {
    let (me, outsider) = (Who::new(1), Who::new(3));
    let mut s = Store::default();
    let p = s.write(&me, "", &[], &project(&[]));
    let mut last = s.write(&me, &p, &[&p], &ticket("t"));
    let t = last.clone();
    // more than a node tells of at once
    for n in 0..100 {
        last = s.write(if n % 10 == 0 { &outsider } else { &me }, &p, &[&last], &comment(&t, &n.to_string()));
    }

    let home = tempfile::tempdir().unwrap();
    let written: Vec<usize> = (0..s.0.len()).collect();
    // the home of a node that has read them, and then one with its folder and keys
    let settled = |home: std::path::PathBuf| {
        let p = p.clone();
        async move {
            for _ in 0..100 {
                if stored(&home).len() >= 102 + 1 + 1 + 92 {
                    return accepts(&home, &p);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("never written: {} events", stored(&home).len());
        }
    };
    let app = s.run(home.path(), &written).await;
    let first = settled(home.path().into()).await;
    assert_eq!(first.graph.len(), 92, "all but the outsider's");
    let whole: BTreeSet<String> = stored(home.path()).into_iter().collect();
    drop(app);

    let key = std::fs::read_to_string(home.path().join("node/key")).unwrap();
    let keys = home.path().join("keys");
    // in any order, the same events
    let (.., wrote) = s.read_with(Some((&keys, &key))).await;
    assert!(wrote.iter().all(|a| *a == first));

    // and started again with all of it, or half of it: that's what there is, once each
    for keep in [whole.len(), 150] {
        let again = tempfile::tempdir().unwrap();
        let node = again.path().join("node");
        std::fs::create_dir_all(node.join("events")).unwrap();
        std::fs::write(node.join("key"), &key).unwrap();
        for id in &whole {
            std::fs::copy(home.path().join("node/events").join(id), node.join("events").join(id)).unwrap();
        }
        let log = std::fs::read_to_string(home.path().join("node/log")).unwrap();
        std::fs::write(node.join("log"), log.lines().take(keep).map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        let app = App::run(Options { home: again.path().into(), keys: keys.clone(), sync: ntwk_syncer::free_address().unwrap(), peers_dir: None, signs: ntwk_tickets::Signs::Me }).await.unwrap();
        assert_eq!(settled(again.path().into()).await, first);
        tokio::time::sleep(Duration::from_secs(1)).await;
        let now = stored(again.path());
        assert_eq!((now.len(), now.into_iter().collect::<BTreeSet<_>>()), (whole.len(), whole.clone()));
        drop(app);
    }
}

/// A store whose node's key isn't here (one shared with a container, say) is still a store: the app reads and
/// writes tickets, and what counts is written once the key is back
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_its_nodes_key_an_app_works_and_writes_no_output() {
    let me = Who::new(1);
    let mut s = Store::default();
    let p = s.write(&me, "", &[], &project(&[]));
    s.write(&me, &p, &[&p], &ticket("t"));
    let home = tempfile::tempdir().unwrap();
    let node = home.path().join("node");
    std::fs::create_dir(&node).unwrap();
    std::fs::write(node.join("key"), "ntwk-node-elsewhere\n").unwrap();
    let app = s.run(home.path(), &[0, 1]).await;
    let mut tickets = Vec::new();
    for _ in 0..100 {
        tickets = app.tickets().await.unwrap();
        if !tickets.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(tickets.len(), 1);
    let mine = app.start("mine", &[]).await.unwrap();
    for _ in 0..100 {
        if app.projects().await.unwrap().iter().any(|p| p.here && p.id == mine) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(stored(home.path()).len(), 3, "what was there, and the new project");
    drop(app);

    // the key is back, for one with this store
    let keys = home.path().join("keys");
    std::fs::write(keys.join("ntwk-node-elsewhere.key"), "07".repeat(32)).unwrap();
    let again = tempfile::tempdir().unwrap();
    let to = again.path().join("node");
    std::fs::create_dir_all(to.join("events")).unwrap();
    for f in ["key", "log"] {
        std::fs::copy(node.join(f), to.join(f)).unwrap();
    }
    for id in stored(home.path()) {
        std::fs::copy(node.join("events").join(&id), to.join("events").join(&id)).unwrap();
    }
    let _app = App::run(Options { home: again.path().into(), keys, sync: ntwk_syncer::free_address().unwrap(), peers_dir: None, signs: ntwk_tickets::Signs::Me }).await.unwrap();
    for _ in 0..100 {
        // the vouch; and of each project, the genesis of its output, and its accepts
        if stored(again.path()).len() == 3 + 1 + 2 + 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(accepts(again.path(), &p).graph.len(), 2);
    assert_eq!(accepts(again.path(), &format!("sha256:{mine}")).graph.len(), 1);
}
