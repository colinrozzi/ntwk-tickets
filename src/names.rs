//! What projects and tickets go by: a ticket by the start of its id, as git's commits do, with
//! `t-` before it; a project by its name, or the start of its id if two have the same one. Shown as
//! short as still says which ([`name_tickets`]), and taken in any longer form too ([`find_ticket`]).
//! It depends on what this node holds, so a name may be longer on one that holds more.

use std::collections::BTreeSet;

use crate::{Change, Project, Ticket};

/// The least of an id that names something, in hex characters
pub const SHORTEST: usize = 6;

/// How much of an id, of those in `all`, no other starts with: at least [`SHORTEST`]
fn enough(id: &str, all: &BTreeSet<String>) -> usize {
    let same = |other: &String| id.bytes().zip(other.bytes()).take_while(|(a, b)| a == b).count();
    // the ones most like it are beside it in order
    let before = all.range(..id.to_string()).next_back().map_or(0, same);
    let after = all.range(id.to_string()..).find(|o| *o != id).map_or(0, same);
    (before.max(after) + 1).clamp(SHORTEST, id.len().max(SHORTEST))
}

fn short<'a>(id: &'a str, all: &BTreeSet<String>) -> &'a str {
    &id[..enough(id, all).min(id.len())]
}

/// Whether this could be the start of an id
fn is_start(x: &str) -> bool {
    x.len() >= SHORTEST && x.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn name_tickets(tickets: &mut [Ticket]) {
    // the names they had before count too: one is never taken for another's
    let all: BTreeSet<String> = tickets.iter().flat_map(|t| [Some(t.id.clone()), t.was.clone()]).flatten().collect();
    for t in tickets {
        t.name = format!("t-{}", short(&t.id, &all));
    }
}

/// Projects come with the names they were given: the ones that share one get ids for names
pub fn name_projects(projects: &mut [Project]) {
    let all: BTreeSet<String> = projects.iter().map(|p| p.id.clone()).collect();
    let given: Vec<String> = projects.iter().map(|p| p.name.clone()).collect();
    for p in projects {
        if p.name.is_empty() || given.iter().filter(|n| **n == p.name).count() > 1 {
            p.name = short(&p.id, &all).to_string();
        }
    }
}

/// Why a name finds nothing
#[derive(Debug, Clone, PartialEq)]
pub struct Unfound {
    pub why: String,
    /// it could be one that isn't here: not one that names nothing, or more than one
    pub missing: bool,
}

/// The ticket this names: `t-3f9a2c`, with or without the `t-`, and as much of its id as you like.
/// A ticket that was moved from the old format goes by the id it had then as well
pub fn find_ticket<'a>(tickets: &'a [Ticket], name: &str) -> Result<&'a Ticket, Unfound> {
    let start = name.strip_prefix("t-").unwrap_or(name).to_ascii_lowercase();
    if !is_start(&start) {
        return Err(Unfound { why: format!("{name} isn't a ticket: they go by t- and the start of their id, at least {SHORTEST} characters"), missing: false });
    }
    one("ticket", name, tickets.iter().filter(|t| t.id.starts_with(&start) || t.was.as_ref().is_some_and(|w| w.starts_with(&start))).collect(), |t| &t.name)
}

/// The plan this names, of those among a ticket's changes: its id, or the start of it
pub fn find_plan<'a>(changes: &'a [Change], name: &str) -> Result<&'a Change, Unfound> {
    let start = name.to_ascii_lowercase();
    one("plan", name, changes.iter().filter(|c| c.kind == "plan" && is_start(&start) && c.id.starts_with(&start)).collect(), |c| &c.id).map_err(|e| could_be(&start, e))
}

/// The project this names: its name, or the start of its id
pub fn find_project<'a>(projects: &'a [Project], name: &str) -> Result<&'a Project, Unfound> {
    let start = name.to_ascii_lowercase();
    // either: a project may be named as another's id starts
    one("project", name, projects.iter().filter(|p| p.here && (p.name == name || (is_start(&start) && p.id.starts_with(&start)))).collect(), |p| &p.name)
}

/// The key this names, of these: whole, or its start
pub fn find_key<'a>(keys: &'a [String], name: &str) -> Result<&'a String, Unfound> {
    let start = name.to_ascii_lowercase();
    one("member", name, keys.iter().filter(|k| is_start(&start) && k.starts_with(&start)).collect(), |k| k).map_err(|e| could_be(&start, e))
}

/// What only goes by its id isn't missing if this couldn't be the start of one
fn could_be(start: &str, e: Unfound) -> Unfound {
    Unfound { missing: e.missing && is_start(start), ..e }
}

fn one<'a, T>(what: &str, name: &str, found: Vec<&'a T>, called: impl Fn(&T) -> &String) -> Result<&'a T, Unfound> {
    match found.as_slice() {
        [x] => Ok(x),
        [] => Err(Unfound { why: format!("no {what} {name}"), missing: true }),
        _ => Err(Unfound { why: format!("more than one {what} {name}: {}", found.iter().map(|x| called(x).as_str()).collect::<Vec<_>>().join(", ")), missing: false }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticket(start: &str) -> Ticket {
        let id = format!("{start:0<64}");
        Ticket { name: String::new(), id, was: None, project: String::new(), project_id: String::new(), parent: None, owner: None, title: String::new(), body: String::new(), reporter: String::new(), assignee: None, status: String::new(), plan: None, verdict: None, comments: 0, links: 0 }
    }

    fn project(name: &str, start: &str) -> Project {
        Project { name: name.into(), id: format!("{start:0<64}"), author: String::new(), members: vec![], managers: vec![], tickets: 0, here: true }
    }

    #[test]
    fn a_ticket_goes_by_the_shortest_start_that_is_its_own() {
        let mut ts = [ticket("3f9a2c1"), ticket("3f9a2c28"), ticket("3f9a2c27"), ticket("3f9b"), ticket("a")];
        name_tickets(&mut ts);
        assert_eq!(ts.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["t-3f9a2c1", "t-3f9a2c28", "t-3f9a2c27", "t-3f9b00", "t-a00000"]);
        for t in &ts {
            for name in [&t.name, &t.name[2..], &t.id, &t.name.to_uppercase().replace("T-", "t-")] {
                assert_eq!(find_ticket(&ts, name).unwrap().id, t.id, "{name}");
            }
        }
        let e = find_ticket(&ts, "t-3f9a2c").unwrap_err().why;
        assert!(e.contains("more than one") && e.contains("t-3f9a2c1, t-3f9a2c28, t-3f9a2c27"), "{e}");
        assert!(find_ticket(&ts, "t-3f9b0").unwrap_err().why.contains("at least 6"));
        assert!(find_ticket(&ts, "t-ffffff").unwrap_err().why.contains("no ticket"));
        assert!(find_ticket(&ts, "").is_err());
    }

    #[test]
    fn a_ticket_goes_by_the_id_it_had_before_too() {
        let mut ts = [ticket("3f9a2c1"), ticket("bb"), ticket("cc")];
        ts[1].was = Some(format!("{:0<64}", "3f9a2c2"));
        ts[2].was = Some(format!("{:0<64}", "dd"));
        name_tickets(&mut ts);
        assert_eq!(ts.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["t-3f9a2c1", "t-bb0000", "t-cc0000"]);
        assert_eq!(find_ticket(&ts, "t-dd0000").unwrap().id, ts[2].id);
        assert_eq!(find_ticket(&ts, "t-3f9a2c2").unwrap().id, ts[1].id);
        assert!(find_ticket(&ts, "t-3f9a2c").unwrap_err().why.contains("more than one"));
    }

    #[test]
    fn a_plan_goes_by_the_start_of_its_id_among_its_tickets_plans() {
        let change = |kind: &str, start: &str| Change { id: format!("{start:0<64}"), author: String::new(), kind: kind.into(), text: String::new(), targets: vec![], plan: None, verdict: None, parents: vec![], depth: 0 };
        let changes = [change("plan", "3f9a2c1"), change("comment", "3f9a2c2"), change("plan", "3f9a2c3"), change("comment", "bb")];
        assert_eq!(find_plan(&changes, "3F9A2C1").unwrap().id, changes[0].id);
        assert!(find_plan(&changes, "3f9a2c").unwrap_err().why.contains("more than one"));
        for none in ["bb0000", "3f9a2c2", "3f9a", ""] {
            assert!(find_plan(&changes, none).unwrap_err().why.contains("no plan"), "{none}");
        }
    }

    #[test]
    fn a_project_goes_by_its_name_unless_another_has_it() {
        let mut ps = [project("ntwk", "11aa22b"), project("chat", "22"), project("ntwk", "11aa22c"), project("220000", "44")];
        name_projects(&mut ps);
        assert_eq!(ps.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["11aa22b", "chat", "11aa22c", "220000"]);
        assert_eq!(find_project(&ps, "chat").unwrap().id, ps[1].id);
        assert_eq!(find_project(&ps, "11aa22c").unwrap().id, ps[2].id);
        assert!(find_project(&ps, "ntwk").is_err(), "which?");
        assert!(find_project(&ps, "220000").unwrap_err().why.contains("more than one"), "one's name, and another's id");
    }

    #[test]
    fn only_a_name_that_could_be_one_is_missing() {
        let key = "ab".repeat(32);
        for (name, missing) in [("ffffff", true), ("ff", false), ("alice!", false), ("", false)] {
            assert_eq!(find_ticket(&[], name).unwrap_err().missing, missing, "{name}");
            assert_eq!(find_plan(&[], name).unwrap_err().missing, missing, "{name}");
            assert_eq!(find_key(std::slice::from_ref(&key), name).unwrap_err().missing, missing, "{name}");
        }
        // a project goes by any name
        assert!(find_project(&[], "alice!").unwrap_err().missing);
        assert!(!find_ticket(&[ticket("3f9a2c1"), ticket("3f9a2c2")], "3f9a2c").unwrap_err().missing);
    }
}
