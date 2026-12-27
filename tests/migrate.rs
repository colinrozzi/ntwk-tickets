//! `migrate`: stores of the old format, signed here as its nodes wrote them, moved on one machine and
//! on two that each have some of the keys.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::slice::from_ref;
use std::time::Duration;

use ed25519_dalek::{Signer, SigningKey};
use ntwk_tickets::migrate::migrate;
use ntwk_tickets::{App, Options, Signs, Ticket, UNLISTED};
use sha2::{Digest, Sha256};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

struct Who(u8);

impl Who {
    fn signing(&self) -> SigningKey {
        SigningKey::from_bytes(&[self.0; 32])
    }

    fn key(&self) -> String {
        hex(self.signing().verifying_key().as_bytes())
    }
}

/// An old node's store in a home, as events are written to it
struct Store(PathBuf);

impl Store {
    fn new(home: &Path) -> Store {
        let node = home.join("keep/node");
        std::fs::create_dir_all(node.join("events")).unwrap();
        Store(node)
    }

    fn write(&self, who: &Who, sm: &str, parents: &[&str], body: &str) -> String {
        let mut text = format!("ntwk 1\nauthor {}\n", who.key());
        if !sm.is_empty() {
            text += &format!("sm {sm}\n");
        }
        parents.iter().for_each(|p| text += &format!("parent {p}\n"));
        text += &format!("body {}\n{body}", body.len());
        let id = hex(&Sha256::digest(&text));
        let file = [who.signing().sign(id.as_bytes()).to_bytes().as_slice(), text.as_bytes()].concat();
        std::fs::write(self.0.join("events").join(&id), file).unwrap();
        let log = std::fs::read_to_string(self.0.join("log")).unwrap_or_default();
        std::fs::write(self.0.join("log"), format!("{log}{id} - - -\n")).unwrap();
        id
    }
}

/// A machine: its keys, by name, and where it moves to
fn machine(dir: &Path, keys: &[(&str, &Who)]) -> (PathBuf, PathBuf) {
    std::fs::create_dir_all(dir.join("keys")).unwrap();
    for (name, who) in keys {
        std::fs::write(dir.join(format!("keys/{name}.key")), hex(&[who.0; 32])).unwrap();
    }
    (dir.join("home"), dir.join("keys"))
}

fn files(home: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(home.join("node/events")).unwrap().map(|f| f.unwrap()).map(|f| (f.file_name().into_string().unwrap(), std::fs::read(f.path()).unwrap())).collect()
}

/// The tickets of a moved store, once they're all read: by title, with what was said and done
async fn read(home: &Path, keys: &Path, n: usize) -> BTreeMap<String, (Ticket, Vec<String>)> {
    let app = App::run(Options { home: home.into(), keys: keys.into(), sync: UNLISTED.into(), peers_dir: None, signs: Signs::Me }).await.unwrap();
    for _ in 0..100 {
        let mut all = BTreeMap::new();
        let mut changes = 0;
        for t in app.tickets().await.unwrap() {
            let c = app.changes(&t.id).await.unwrap();
            changes += c.len();
            all.insert(t.title.clone(), (t, c.into_iter().map(|c| c.text).collect()));
        }
        if changes == n {
            return all;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never {n} changes: {:?}", app.tickets().await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tickets_move_with_all_that_counted_and_each_machine_signs_its_own() {
    // me on both machines, whose runners have keys of their own; someone who left; no one's
    let (me, here, there, gone, outsider) = (Who(1), Who(2), Who(3), Who(4), Who(5));
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old");
    let s = Store::new(&old);
    let p = s.write(&me, "", &[], &format!("kind project\nname p\nmember {}\nnonce 1\n", gone.key()));
    let add = s.write(&me, &p, &[&p], &format!("kind add\nkey {}\n", here.key()));
    let add = s.write(&me, &p, &[&add], &format!("kind add\nkey {}\n", there.key()));
    s.write(&me, &p, &[&add], &format!("kind remove\nkey {}\n", gone.key()));
    let status = |x: &str| format!("kind status\nproject {p}\nstatus {x}\n");
    let say = |x: &str| format!("kind comment\nproject {p}\n\n{x}");

    let a = s.write(&me, "", &[], &format!("kind ticket\nproject {p}\ntitle a\nnonce 1\n\nits body\n\nin two parts"));
    let x = s.write(&here, &a, &[&a], &say("from here"));
    // it didn't count, and what follows it does
    let x = s.write(&outsider, &a, &[&x], &say("spam"));
    let x = s.write(&there, &a, &[&x], &say("from there"));
    let x = s.write(&me, &a, &[&x], &format!("kind assign\nproject {p}\nkey {}\n", there.key()));
    let x = s.write(&there, &a, &[&x], &status("in-progress"));
    s.write(&here, &a, &[&x], &format!("kind link\nproject {p}\nref https://example.com/pr/1\n"));

    // a runner's own: my status didn't count, as it wasn't mine to set, and by the new rules it would
    let b = s.write(&here, "", &[], &format!("kind ticket\nproject {p}\nparent {a}\ntitle b\nnonce 1\n\n"));
    let x = s.write(&me, &b, &[&b], &status("closed"));
    s.write(&here, &b, &[&x], &status("done"));
    // of a ticket that isn't here; its author is out, and what they said stays. Two at once
    let lost = "ab".repeat(32);
    let c = s.write(&gone, "", &[], &format!("kind ticket\nproject {p}\nparent {lost}\ntitle c\nnonce 1\n\n"));
    s.write(&me, &c, &[&c], &say("one"));
    s.write(&me, &c, &[&c], &say("two"));
    s.write(&me, &c, &[&lost], &say("after one that's lost"));

    // with every key but the ones of who left: all of it is made, and what can be is signed
    let one = machine(&dir.path().join("one"), &[("ntwk-me", &me), ("ntwk-runner", &here)]);
    let said = migrate(from_ref(&old), &one.0, &one.1, true).await.unwrap();
    assert!(said.contains("nothing was written") && !one.0.exists(), "{said}");
    let said = migrate(from_ref(&old), &one.0, &one.1, false).await.unwrap();
    for x in ["read 18 events", "moved 15 events", "8 signed again with ntwk-me", "2 NOT HERE", "1 NOT HERE", &there.key(), &gone.key(), "didn't count", "isn't here", "wrote 12 events"] {
        assert!(said.contains(x), "{x}: {said}");
    }

    // the other has the other runner's key, and what the first signed: the same ids, and now all but
    // the one no machine has the key of
    let two = machine(&dir.path().join("two"), &[("ntwk-me", &me), ("ntwk-runner", &there)]);
    let alone = migrate(from_ref(&old), &two.0.join("alone"), &two.1, false).await.unwrap();
    let both = migrate(&[old.clone(), one.0.clone()], &two.0, &two.1, false).await.unwrap();
    assert!(alone.contains("wrote 10 events") && both.contains("wrote 14 events") && both.contains("4 signed already by"), "{alone}{both}");
    let ids = |s: &str| s.split("ids ").nth(1).unwrap()[..12].to_string();
    assert_eq!([ids(&alone), ids(&both)], [ids(&said), ids(&said)]);
    let (first, second, all) = (files(&one.0), files(&two.0.join("alone")), files(&two.0));
    let union: BTreeMap<_, _> = first.into_iter().chain(second).collect();
    assert_eq!(union, all, "each wrote its part of the same");

    // someone who left is on a third, which has it all
    let three = machine(&dir.path().join("three"), &[("ntwk-me", &gone)]);
    let whole = migrate(&[old.clone(), two.0.clone()], &three.0, &three.1, false).await.unwrap();
    assert!(whole.contains("wrote 15 events") && !whole.contains("NOT HERE"), "{whole}");
    let tickets = read(&three.0, &three.1, 8).await;
    let (ta, tb, tc) = (&tickets["a"], &tickets["b"], &tickets["c"]);
    assert_eq!((ta.0.status.as_str(), ta.0.assignee.clone(), ta.0.body.as_str(), ta.0.was.as_ref()), ("in-progress", Some(there.key()), "its body\n\nin two parts", Some(&a)));
    assert_eq!(ta.1, ["from here", "from there", &there.key(), "in-progress", "https://example.com/pr/1"]);
    assert_eq!((tb.0.status.as_str(), tb.0.parent.as_ref(), &tb.0.reporter, &tb.1), ("done", Some(&ta.0.id), &here.key(), &vec!["done".to_string()]));
    assert_eq!((tc.0.parent.as_ref(), &tc.0.reporter), (Some(&lost), &gone.key()));
    assert_eq!(tc.1.iter().map(|x| x.as_str()).collect::<BTreeSet<_>>(), BTreeSet::from(["one", "two"]));

    // it's done once, and from what was signed only
    let again = migrate(from_ref(&old), &one.0, &one.1, false).await.unwrap_err();
    assert!(again.contains("there already"), "{again}");
    let event = s.0.join("events").join(&c);
    let mut file = std::fs::read(&event).unwrap();
    file[3] ^= 1;
    std::fs::write(&event, file).unwrap();
    let e = migrate(&[old], &dir.path().join("four"), &one.1, false).await.unwrap_err();
    assert!(e.contains(&c) && e.contains("isn't signed by its author") && !dir.path().join("four/node").exists(), "{e}");
}

/// The rules changed who may: a status by a ticket's owner, who neither created the project nor is its
/// assignee, would be lost. It says so, and writes nothing
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_the_new_rules_would_make_different_is_not_moved() {
    let (creator, person, runner) = (Who(1), Who(2), Who(3));
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old");
    let s = Store::new(&old);
    let p = s.write(&creator, "", &[], &format!("kind project\nname p\nmember {}\nmember {}\nnonce 1\n", person.key(), runner.key()));
    let t = s.write(&runner, "", &[], &format!("kind ticket\nproject {p}\nowner {}\ntitle mine\nnonce 1\n\n", person.key()));
    s.write(&person, &t, &[&t], &format!("kind status\nproject {p}\nstatus done\n"));
    let m = machine(&dir.path().join("m"), &[("ntwk-me", &person), ("ntwk-runner", &runner)]);
    let e = migrate(&[old], &m.0, &m.1, false).await.unwrap_err();
    assert!(e.contains("\"mine\"") && e.contains("status") && !m.0.join("node").exists(), "{e}");
}
