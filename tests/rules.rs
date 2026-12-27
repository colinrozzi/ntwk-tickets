//! What counts, whoever wrote it: stores of events signed here, as a node that doesn't refuse what
//! ntwk-tickets does could write them, read by an app on its own.

use std::path::Path;
use std::time::Duration;

use ed25519_dalek::{Signer, SigningKey};
use ntwk_tickets::{App, Change, Options, Ticket};
use sha2::{Digest, Sha256};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

struct Who(SigningKey);

impl Who {
    fn new(seed: u8) -> Who {
        Who(SigningKey::from_bytes(&[seed; 32]))
    }

    fn key(&self) -> String {
        hex(self.0.verifying_key().as_bytes())
    }
}

struct Event {
    id: String,
    log: String,
    file: Vec<u8>,
}

/// The events of a store, in the order written
#[derive(Default)]
struct Store(Vec<Event>);

impl Store {
    /// Write an event: answers its id
    fn write(&mut self, who: &Who, sm: Option<&str>, parents: &[&str], body: &str) -> String {
        self.write_as(who, &who.key(), sm, parents, body)
    }

    /// Write one that says it's by this author, whoever signs it: no node would admit it
    fn write_as(&mut self, who: &Who, author: &str, sm: Option<&str>, parents: &[&str], body: &str) -> String {
        let mut text = format!("ntwk 1\nauthor {author}\n");
        if let Some(sm) = sm {
            text += &format!("sm {sm}\n");
        }
        for p in parents {
            text += &format!("parent {p}\n");
        }
        text += &format!("body {}\n{body}", body.len());
        let id = hex(&Sha256::digest(&text));
        let mut file = who.0.sign(id.as_bytes()).to_bytes().to_vec();
        file.extend(text.as_bytes());
        let after = if parents.is_empty() { "-".to_string() } else { parents.join(",") };
        self.0.push(Event { id: id.clone(), log: format!("{id} {} {} {after}\n", sm.unwrap_or("-"), who.key()), file });
        id
    }

    async fn read(&self, home: &Path, backwards: bool) -> App {
        let node = home.join("node");
        std::fs::create_dir_all(node.join("events")).unwrap();
        for e in &self.0 {
            std::fs::write(node.join("events").join(&e.id), &e.file).unwrap();
        }
        let mut log: Vec<&str> = self.0.iter().map(|e| e.log.as_str()).collect();
        if backwards {
            log.reverse();
        }
        std::fs::write(node.join("log"), log.concat()).unwrap();
        App::run(Options { home: home.into(), keys: home.join("keys"), sync: ntwk_syncer::free_address().unwrap(), peers_dir: None, signs: ntwk_tickets::Signs::Me }).await.unwrap()
    }
}

/// What an app makes of these events, once it has read them all: the same in either order
async fn read(store: &Store, project: &str) -> (Vec<String>, Vec<(Ticket, Vec<Change>)>) {
    let mut both = Vec::new();
    for backwards in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let app = store.read(home.path(), backwards).await;
        let mut last = None;
        for _ in 0..100 {
            let members = app.projects().await.unwrap().into_iter().find(|p| p.id == project).map(|p| p.members).unwrap_or_default();
            let mut all = Vec::new();
            for t in app.tickets().await.unwrap() {
                all.push(app.ticket(&t.id).await.unwrap().unwrap());
            }
            let now = Some((members, all));
            if now == last && !last.as_ref().unwrap().0.is_empty() {
                break;
            }
            last = now;
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        both.push(last.unwrap());
    }
    assert_eq!(both[0], both[1], "whatever order they came in");
    both.pop().unwrap()
}

fn texts(c: &[Change]) -> Vec<&str> {
    c.iter().map(|c| c.text.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_its_author_might_not_write_does_not_count() {
    let (me, member, outsider) = (Who::new(1), Who::new(2), Who::new(3));
    let mut s = Store::default();
    let p = s.write(&me, None, &[], &format!("kind project\nname p\nmember {}\nnonce 1\n", member.key()));
    let q = s.write(&me, None, &[], "kind project\nname q\nnonce 1\n");
    s.write(&outsider, Some(&p), &[&p], &format!("kind add\nkey {}\n", outsider.key()));
    s.write(&outsider, None, &[], &format!("kind ticket\nproject {p}\ntitle spam\nnonce 1\n\n"));

    let t = s.write(&me, None, &[], &format!("kind ticket\nproject {p}\ntitle t\nnonce 1\n\nbody"));
    let on = |e: &str| format!("{e}\nproject {p}\n");
    let c = s.write(&member, Some(&t), &[&t], &format!("{}\nfine", on("kind comment")));
    // a member who's neither its reporter nor its assignee, and takes it for themselves
    let x = s.write(&member, Some(&t), &[&c], &format!("{}status closed\n", on("kind status")));
    let x = s.write(&member, Some(&t), &[&x], &format!("{}key {}\n", on("kind assign"), member.key()));
    let x = s.write(&member, Some(&t), &[&x], &format!("{}status done\n", on("kind status")));
    // no member
    let x = s.write(&outsider, Some(&t), &[&x], &format!("{}\nbuy now", on("kind comment")));
    // no such status; another project's; and one that says it follows nothing
    let x = s.write(&me, Some(&t), &[&x], &format!("{}status finished\n", on("kind status")));
    s.write(&me, Some(&t), &[&x], &format!("kind comment\nproject {q}\n\nelsewhere"));
    s.write(&member, Some(&t), &[], &format!("{}\nout of the blue", on("kind comment")));

    let (members, tickets) = read(&s, &p).await;
    let mut want = vec![me.key(), member.key()];
    want.sort();
    assert_eq!(members, want);
    assert_eq!(tickets.len(), 1, "not the outsider's");
    let (ticket, changes) = &tickets[0];
    assert_eq!((ticket.status.as_str(), ticket.assignee.as_ref(), ticket.comments), ("open", None, 2));
    let mut said = texts(changes);
    said.sort();
    assert_eq!(said, ["fine", "out of the blue"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_may_is_judged_by_what_they_had_seen() {
    let (me, a, b) = (Who::new(1), Who::new(2), Who::new(3));
    let mut s = Store::default();
    let p = s.write(&me, None, &[], &format!("kind project\nname p\nmember {}\nmember {}\nnonce 1\n", a.key(), b.key()));
    // I remove a, as a adds c: both had the right to, so both count
    let c = Who::new(4);
    let out = s.write(&me, Some(&p), &[&p], &format!("kind remove\nkey {}\n", a.key()));
    s.write(&a, Some(&p), &[&p], &format!("kind add\nkey {}\n", c.key()));
    // but a, who has seen it, may do nothing more
    s.write(&a, Some(&p), &[&out], &format!("kind remove\nkey {}\n", b.key()));

    // many of the same, as which of two concurrent events is first is by their ids
    let mut want = Vec::new();
    for n in 0..6 {
        let on = |e: &str| format!("{e}\nproject {p}\n");
        let t = s.write(&me, None, &[], &format!("kind ticket\nproject {p}\ntitle {n}\nnonce {n}\n\n"));
        let mine = s.write(&me, Some(&t), &[&t], &format!("{}key {}\n", on("kind assign"), a.key()));
        // it goes from a to b, as a sets its status
        let to_b = s.write(&me, Some(&t), &[&mine], &format!("{}key {}\n", on("kind assign"), b.key()));
        let by_a = s.write(&a, Some(&t), &[&mine], &format!("{}status in-progress\n", on("kind status")));
        // after which it isn't a's
        let late = s.write(&a, Some(&t), &[&to_b, &by_a], &format!("{}status closed\n", on("kind status")));
        if n % 2 == 0 {
            want.push((n.to_string(), "in-progress"));
        } else {
            s.write(&b, Some(&t), &[&late], &format!("{}status done\n", on("kind status")));
            want.push((n.to_string(), "done"));
        }
    }
    let (members, mut tickets) = read(&s, &p).await;
    let mut left = vec![me.key(), b.key(), c.key()];
    left.sort();
    assert_eq!(members, left);
    tickets.sort_by(|x, y| x.0.title.cmp(&y.0.title));
    assert_eq!(tickets.iter().map(|(t, _)| (t.title.clone(), t.status.as_str())).collect::<Vec<_>>(), want);
    assert!(tickets.iter().all(|(t, _)| t.assignee == Some(b.key())));
}

/// A parent is another machine, which may come later or never: it says where a ticket belongs, and
/// no more
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_parent_is_kept_as_it_was_written_and_never_costs_a_ticket() {
    let me = Who::new(1);
    let mut s = Store::default();
    let p = s.write(&me, None, &[], "kind project\nname p\nnonce 1\n");
    let top = s.write(&me, None, &[], &format!("kind ticket\nproject {p}\ntitle a\nnonce 1\n\n"));
    let gone = "ab".repeat(32);
    s.write(&me, None, &[], &format!("kind ticket\nproject {p}\nparent {top}\ntitle b\nnonce 1\n\nparent {gone}"));
    s.write(&me, None, &[], &format!("kind ticket\nproject {p}\nparent {gone}\ntitle c\nnonce 1\n\n"));
    s.write(&me, None, &[], &format!("kind ticket\nproject {p}\nparent a ticket\ntitle d\nnonce 1\n\n"));
    // what follows a ticket doesn't move it
    s.write(&me, Some(&top), &[&top], &format!("kind comment\nproject {p}\nparent {gone}\n\nhello"));

    let (_, mut tickets) = read(&s, &p).await;
    tickets.sort_by(|x, y| x.0.title.cmp(&y.0.title));
    let parents: Vec<(&str, Option<&str>)> = tickets.iter().map(|(t, _)| (t.title.as_str(), t.parent.as_deref())).collect();
    assert_eq!(parents, [("a", None), ("b", Some(top.as_str())), ("c", Some(gone.as_str())), ("d", None)]);
}

/// A ticket a runner opened says whose runner it is, and that person runs it too: for good, as it's
/// in the genesis, and no one else does by saying so later
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tickets_owner_runs_it_whoever_it_is_given_to() {
    let (me, runner, member) = (Who::new(1), Who::new(2), Who::new(3));
    let mut s = Store::default();
    let p = s.write(&me, None, &[], &format!("kind project\nname p\nmember {}\nmember {}\nnonce 1\n", runner.key(), member.key()));
    let t = s.write(&runner, None, &[], &format!("kind ticket\nproject {p}\nowner {}\ntitle t\nnonce 1\n\n", me.key()));
    let x = s.write(&me, Some(&t), &[&t], &format!("kind assign\nproject {p}\nkey {}\n", runner.key()));
    let x = s.write(&member, Some(&t), &[&x], &format!("kind comment\nproject {p}\nowner {}\n\nmine", member.key()));
    let x = s.write(&member, Some(&t), &[&x], &format!("kind status\nproject {p}\nowner {}\nstatus closed\n", member.key()));
    s.write(&me, Some(&t), &[&x], &format!("kind status\nproject {p}\nstatus done\n"));

    let (_, tickets) = read(&s, &p).await;
    let (ticket, changes) = &tickets[0];
    assert_eq!((ticket.status.as_str(), &ticket.reporter, ticket.assignee.as_ref()), ("done", &runner.key(), Some(&runner.key())));
    assert_eq!(texts(changes), [runner.key().as_str(), "mine", "done"]);
}

/// A project's events and its tickets' don't follow each other, so an assign is judged by who was
/// ever a member, whichever came first
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_ticket_is_only_given_to_who_was_ever_a_member() {
    let (me, gone, late, stranger) = (Who::new(1), Who::new(2), Who::new(3), Who::new(4));
    let mut s = Store::default();
    let p = s.write(&me, None, &[], &format!("kind project\nname p\nmember {}\nnonce 1\n", gone.key()));
    let status = |x: &str| format!("kind status\nproject {p}\nstatus {x}\n");
    let assign = |to: &Who| format!("kind assign\nproject {p}\nkey {}\n", to.key());
    let mut ticket = |title: &str, to: &Who| {
        let t = s.write(&me, None, &[], &format!("kind ticket\nproject {p}\ntitle {title}\nnonce 1\n\n"));
        let a = s.write(&me, Some(&t), &[&t], &assign(&gone));
        let a = s.write(&me, Some(&t), &[&a], &assign(to));
        // which is for whoever it was given to
        let x = s.write(to, Some(&t), &[&a], &status("done"));
        (t, x)
    };
    ticket("a: to one who left", &gone);
    ticket("b: to one who joined later", &late);
    let (t, x) = ticket("c: to a stranger", &stranger);
    // the stranger can't pass it on either, and it's still the last member's it was given to
    let x = s.write(&stranger, Some(&t), &[&x], &assign(&me));
    s.write(&gone, Some(&t), &[&x], &status("in-progress"));

    let out = s.write(&me, Some(&p), &[&p], &format!("kind remove\nkey {}\n", gone.key()));
    let add = s.write(&me, Some(&p), &[&out], &format!("kind add\nkey {}\n", late.key()));
    // who isn't a member can't make the stranger one
    s.write(&stranger, Some(&p), &[&add], &format!("kind add\nkey {}\n", stranger.key()));

    let (members, mut tickets) = read(&s, &p).await;
    let mut left = vec![me.key(), late.key()];
    left.sort();
    assert_eq!(members, left);
    tickets.sort_by(|x, y| x.0.title.cmp(&y.0.title));
    let are: Vec<_> = tickets.iter().map(|(t, _)| (&t.title[..1], t.status.as_str(), t.assignee.clone().unwrap())).collect();
    assert_eq!(are, [("a", "done", gone.key()), ("b", "done", late.key()), ("c", "in-progress", gone.key())]);
    assert_eq!(texts(&tickets[2].1), [gone.key().as_str(), "in-progress"]);
}

/// A node checks who an event is by before it stores it. The rules don't lean on that: no author
/// isn't the no one a ticket is given to at first
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_event_by_no_one_does_not_count() {
    let me = Who::new(1);
    let mut s = Store::default();
    let p = s.write(&me, None, &[], "kind project\nname p\nnonce 1\n");
    let t = s.write(&me, None, &[], &format!("kind ticket\nproject {p}\ntitle t\nnonce 1\n\n"));
    let x = s.write_as(&me, "", Some(&t), &[&t], &format!("kind status\nproject {p}\nstatus closed\n"));
    let x = s.write_as(&me, "", Some(&t), &[&x], &format!("kind assign\nproject {p}\nkey {}\n", me.key()));
    s.write_as(&me, "", Some(&t), &[&x], &format!("kind comment\nproject {p}\n\nboo"));

    let (_, tickets) = read(&s, &p).await;
    let (ticket, changes) = &tickets[0];
    assert_eq!((ticket.status.as_str(), ticket.assignee.as_ref()), ("open", None));
    assert!(changes.is_empty(), "{changes:?}");
}
