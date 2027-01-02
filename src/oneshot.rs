//! One-shot commands, for people, scripts and agents: `ntwk-tickets ls`, `new`, `comment`, ...
//!
//! Each starts an app of its own, in a home no other process is using, unlisted and without its
//! actors' logs; catches up with the cores on this machine; does the one thing; and waits until
//! another node has it. stdout is the answer (a table, a ticket, or JSON), stderr is everything else.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::io::Write;
use std::process::ExitCode;
use std::time::Duration;

use ntwk_tickets::follow::{Follower, Look, EVERY};
use ntwk_tickets::names::{find_key, find_plan, find_project, find_ticket, Unfound};
use ntwk_tickets::{is_repo, App, Change, Options, Project, Signs, Ticket, MAX_REPO, STATUSES, UNLISTED, VERDICTS};

use crate::merged::{ask_all, finished, prs, since_finished, Pr};
use crate::{home, USAGE};

pub const COMMANDS: [&str; 13] = ["me", "projects", "project", "new", "ls", "show", "status", "assign", "comment", "link", "plan", "review", "merged"];

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

/// Asked wrongly; no other node is up, so nothing was written, or what was read is only what this home had read so far;
/// timed out (as timeout(1) says it)
pub const MISUSED: u8 = 2;
const ALONE: u8 = 3;
const TIMED_OUT: u8 = 124;

/// How often the app is asked again while waiting
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug, PartialEq)]
struct Args {
    json: bool,
    timeout: Duration,
    project: Option<String>,
    status: Option<String>,
    assignee: Option<String>,
    parent: Option<String>,
    /// plan: the repos it changes
    targets: Vec<String>,
    signs: Signs,
    /// project add: to every project
    all: bool,
    /// show: every ticket, and each again when it changes
    follow: bool,
    /// the command's arguments
    words: Vec<String>,
}

/// Options come before a ticket's body, a comment, or what a plan or a review says, which is taken as it is. `--` ends them, for
/// one that starts with an option
fn parse(command: &str, args: &[&str]) -> Result<Args, String> {
    // how many words come before the text
    let before = match command {
        "new" => 2,
        "comment" | "plan" => 1,
        "review" => 3,
        _ => usize::MAX,
    };
    let mut a = Args { json: false, timeout: DEFAULT_TIMEOUT, project: None, status: None, assignee: None, parent: None, targets: Vec::new(), signs: Signs::Me, all: false, follow: false, words: Vec::new() };
    let mut timed = false;
    let mut it = args.iter();
    let mut options = true;
    while let Some(&arg) = it.next() {
        if !options || !arg.starts_with("--") {
            a.words.push(arg.to_string());
            options &= a.words.len() <= before;
            continue;
        }
        let mut value = || it.next().map(|v| v.to_string()).ok_or(format!("{arg} wants a value"));
        match arg {
            "--" => options = false,
            "--json" => a.json = true,
            "--project" if matches!(command, "ls" | "merged") => a.project = Some(value()?),
            "--status" if command == "ls" => a.status = Some(value()?),
            "--assignee" if command == "ls" => a.assignee = Some(value()?),
            "--parent" if matches!(command, "ls" | "new") => a.parent = Some(value()?),
            "--target" if command == "plan" => a.targets.push(value()?),
            "--all" if command == "project" => a.all = true,
            "--follow" if command == "show" => a.follow = true,
            "--as" => match value()?.as_str() {
                "coordinator" => a.signs = Signs::Coordinator,
                // what an agent says, links and opens, and how the ticket it was given stands. Whose it is stays a person's to set
                "runner" if matches!(command, "comment" | "link" | "new" | "status" | "plan" | "review") => a.signs = Signs::Runner,
                "runner" => return Err(format!("{command} has no --as runner: only comment, link, new, status, plan and review do")),
                who => return Err(format!("--as is coordinator or runner, not {who}")),
            },
            "--timeout" => {
                let v = value()?;
                timed = true;
                a.timeout = v.parse().ok().filter(|n| *n > 0).map(Duration::from_secs).ok_or(format!("--timeout is a number of seconds, not {v}"))?;
            }
            _ => return Err(format!("{command} has no option {arg}")),
        }
    }
    let words: Vec<&str> = a.words.iter().map(|w| w.as_str()).collect();
    if a.follow && !a.json {
        return Err("--follow is for a program to read: it wants --json".to_string());
    }
    if a.follow && timed {
        return Err("--follow goes on until it's stopped, so it has no --timeout".to_string());
    }
    let right = match (command, words.as_slice()) {
        ("show", _) if a.follow => words.is_empty(),
        ("merged", _) | ("me" | "projects" | "ls", []) | ("show", [_]) | ("status" | "assign" | "link", [_, _]) => true,
        ("project", ["add", _]) => a.all,
        ("project", _) if a.all => false,
        ("project", ["new", _, ..] | ["add" | "remove" | "manager" | "join", _, _]) => true,
        ("new" | "comment" | "plan", [_, _, ..]) | ("review", [_, _, _, ..]) => true,
        _ => false,
    };
    if !right {
        return Err(format!("{command}: wrong arguments"));
    }
    let status = if command == "status" { Some(words[1]) } else { a.status.as_deref() };
    if let Some(s) = status.filter(|s| !STATUSES.contains(s)) {
        return Err(format!("{s} isn't a status: one of {}", STATUSES.join(", ")));
    }
    if command == "plan" {
        if a.targets.is_empty() {
            return Err("a plan wants a --target for each repo it changes".to_string());
        }
        if let Some(t) = a.targets.iter().find(|t| !is_repo(t)) {
            return Err(format!("{t} isn't a target: that's a repo's name, as ntwk-tickets, of at most {MAX_REPO} letters, digits, -, _ and ., and no - first"));
        }
    }
    if command == "review" {
        if !VERDICTS.contains(&words[2]) {
            return Err(format!("{} isn't a verdict: one of {}", words[2], VERDICTS.join(", ")));
        }
        if words[2] != "approve" && words[3..].join(" ").trim().is_empty() {
            return Err(format!("a review that says {} says what", words[2]));
        }
    }
    Ok(a)
}

/// Why a command didn't do it
enum Failed {
    /// no other node is up that would take it
    Alone(String),
    /// it names something that isn't here
    Missing(String),
    Because(String),
}

impl From<String> for Failed {
    fn from(e: String) -> Self {
        Failed::Because(e)
    }
}

impl From<Unfound> for Failed {
    fn from(e: Unfound) -> Self {
        if e.missing { Failed::Missing(e.why) } else { Failed::Because(e.why) }
    }
}

pub async fn main(command: &str, args: &[&str]) -> ExitCode {
    let args = match parse(command, args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("ntwk-tickets: {e}\n{USAGE}");
            return ExitCode::from(MISUSED);
        }
    };
    if args.follow {
        return match follow(&args).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("ntwk-tickets: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let waiting = RefCell::new("starting up".to_string());
    let lacks = Cell::new(None);
    let done = tokio::time::timeout(args.timeout, run(command, &args, &waiting, &lacks)).await;
    let alone = lacks.get() == Some(LONE);
    match done {
        Ok(Ok(())) if alone => ExitCode::from(ALONE),
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(Failed::Missing(e))) if lacks.get().is_some() => {
            eprintln!("ntwk-tickets: {e} ({}: it may not have come yet)", lacks.get().unwrap_or_default());
            if alone { ExitCode::from(ALONE) } else { ExitCode::FAILURE }
        }
        Ok(Err(Failed::Because(e) | Failed::Missing(e))) => {
            eprintln!("ntwk-tickets: {e}");
            ExitCode::FAILURE
        }
        Ok(Err(Failed::Alone(what))) => {
            eprintln!("ntwk-tickets: {what} (`ntwk-tickets keep` runs one), so nothing was written");
            ExitCode::from(ALONE)
        }
        Err(_) => {
            eprintln!("ntwk-tickets: timed out after {}s: {}", args.timeout.as_secs(), waiting.borrow());
            ExitCode::from(TIMED_OUT)
        }
    }
}

/// What a command answers with
enum Answer {
    Project(String),
    /// all of them, with whom they each have now
    Projects,
    Ticket(String),
}

/// An app of this command's own, in a home no other process is using
async fn start(args: &Args) -> Result<App, String> {
    let mut opts = Options::new(home().join("cli"), UNLISTED.to_string());
    opts.signs = args.signs;
    App::run_spare(opts, false, &home().join("spare"), false).await
}

/// `waiting`: what it's at; `lacks`: why this home may not have all that the others do, if so ([`BEHIND`] or [`LONE`])
async fn run(command: &str, args: &Args, waiting: &RefCell<String>, lacks: &Cell<Option<&'static str>>) -> Result<(), Failed> {
    let app = start(args).await?;
    let now = |what: &str| *waiting.borrow_mut() = what.to_string();
    let words: Vec<&str> = args.words.iter().map(|w| w.as_str()).collect();
    if command == "me" {
        return print(args.json, app.writer(), || println!("{}", app.writer())).map_err(Failed::from);
    }

    now("catching up with the other nodes");
    let caught_up = app.caught_up().await?;
    let alone = caught_up.is_none();
    if caught_up == Some(false) {
        lacks.set(Some(BEHIND));
        eprintln!("ntwk-tickets: {BEHIND}: this goes by what's here so far, which may be old");
    }
    if matches!(command, "projects" | "ls" | "show") {
        if alone {
            lacks.set(Some(LONE));
            eprintln!("ntwk-tickets: {LONE}: this is what this home had read so far, which may not be all it has");
        }
        return match command {
            "projects" => projects(&app, args.json).await.map_err(Failed::from),
            "ls" => ls(&app, args).await,
            _ => show(&app, words[0], args.json).await,
        };
    }

    // nothing is written until someone is there to take it: else it would wait in this home, and
    // happen whenever a later command took that up
    if alone {
        return Err(Failed::Alone(LONE.to_string()));
    }
    if command == "merged" {
        return merged(&app, args, &now).await;
    }
    // what's written, each event with its project; and what to show for it. No event: it was so already
    let me = app.key().to_string();
    let (written, answer): (Vec<(String, String)>, Answer) = match (command, words.as_slice()) {
        ("project", ["new", name, members @ ..]) => {
            mine_up(&app).await?;
            let members: Vec<String> = members.iter().map(|m| key(m, &me)).collect::<Result<_, _>>()?;
            let id = app.start(name, &members).await?;
            (vec![(id.clone(), id.clone())], Answer::Project(id))
        }
        ("project", ["add", k]) => {
            let k = key(k, &me)?;
            // the ones whoever signs may add to: a project may be here that they're no longer in
            let projects = app.projects().await?;
            let (theirs, others): (Vec<&Project>, Vec<&Project>) = projects.iter().filter(|p| p.here && !p.members.contains(&k)).partition(|p| p.members.iter().any(|m| m == app.writer()));
            for p in others {
                eprintln!("ntwk-tickets: not {}: {} isn't a member of it", line(&p.name), who(app.writer()));
            }
            for p in &theirs {
                others_up(&app, &p.id, &p.name).await?;
            }
            let mut written = Vec::new();
            for p in theirs {
                written.push((p.id.clone(), app.add(&p.id, &k).await?));
            }
            (written, Answer::Projects)
        }
        ("project", ["join", id, via]) => {
            mine_up(&app).await?;
            let (id, via) = (key(id, &me).map_err(|_| "join wants the project's whole id, 64 hex".to_string())?, key(via, &me)?);
            now("the project hasn't come: is a node of that member's up here, and are you a member (`ntwk-tickets me` is your key)?");
            app.join(&id, &via).await?;
            while !app.projects().await?.iter().any(|p| p.here && p.id == id) {
                tokio::time::sleep(POLL).await;
            }
            if app.caught_up().await? == Some(false) {
                eprintln!("ntwk-tickets: {BEHIND}: not all of the project may have come yet");
            }
            (vec![(id.clone(), id.clone())], Answer::Project(id))
        }
        ("project", [change, name, k]) => {
            let projects = app.projects().await?;
            let p = find_project(&projects, name)?;
            others_up(&app, &p.id, &p.name).await?;
            let event = if *change == "add" {
                let k = key(k, &me)?;
                if p.members.contains(&k) { None } else { Some(app.add(&p.id, &k).await?) }
            } else if *change == "manager" {
                let k = member(&p.members, k, &me)?;
                if p.managers.contains(k) { None } else { Some(app.manager(&p.id, k).await?) }
            } else {
                Some(app.remove(&p.id, member(&p.members, k, &me)?).await?)
            };
            (event.map(|e| (p.id.clone(), e)).into_iter().collect(), Answer::Project(p.id.clone()))
        }
        ("new", [name, title, body @ ..]) => {
            let projects = app.projects().await?;
            let p = find_project(&projects, name)?;
            others_up(&app, &p.id, &p.name).await?;
            let tickets = app.tickets().await?;
            let parent = args.parent.as_deref().map(|t| find_ticket(&tickets, t)).transpose()?;
            if let Some(t) = parent.filter(|t| t.project_id != p.id) {
                return Err(format!("{} is in {}, and a ticket's parent is in its own project", t.name, line(&t.project)).into());
            }
            let id = app.open_under(&p.id, title, &body.join(" "), parent.map_or("", |t| &t.id)).await?;
            (vec![(p.id.clone(), id.clone())], Answer::Ticket(id))
        }
        (_, [name, rest @ ..]) => {
            let tickets = app.tickets().await?;
            let t = find_ticket(&tickets, name)?;
            others_up(&app, &t.project_id, &t.project).await?;
            let said = rest.join(" ");
            let event = match command {
                "status" if t.status == said => None,
                "status" => Some(app.set_status(&t.id, &said).await?),
                "assign" => {
                    let projects = app.projects().await?;
                    let p = projects.iter().find(|p| p.id == t.project_id).ok_or("its project is gone".to_string())?;
                    let to = member(&p.members, &said, &me)?;
                    if t.assignee.as_ref() == Some(to) { None } else { Some(app.assign(&t.id, to).await?) }
                }
                "comment" => Some(app.comment(&t.id, &said).await?),
                "plan" => Some(app.plan(&t.id, &args.targets, &said).await?),
                "review" => {
                    let changes = app.changes(&t.id).await?;
                    let plan = find_plan(&changes, rest[0]).map_err(|e| Unfound { why: format!("{}: a review names a plan of {}", e.why, t.name), ..e })?;
                    Some(app.review(&t.id, &plan.id, rest[1], &rest[2..].join(" ")).await?)
                }
                _ => Some(app.link(&t.id, &said).await?),
            };
            (event.map(|e| (t.project_id.clone(), e)).into_iter().collect(), Answer::Ticket(t.id.clone()))
        }
        _ => return Err(format!("{command}: wrong arguments").into()),
    };
    for (project, event) in written {
        now(WRITTEN);
        // a project that's new to my nodes has to reach one of them, not only its other members'
        let whose = (command == "project" && matches!(words[0], "new" | "join")).then_some(me.as_str());
        reach(&app, &project, &event, whose).await?;
    }
    match answer {
        Answer::Projects => projects(&app, args.json).await?,
        Answer::Project(id) => {
            let p = app.projects().await?.into_iter().find(|p| p.id == id).ok_or("the project is gone".to_string())?;
            print(args.json, &p, || print_project(&p))?;
        }
        Answer::Ticket(id) => {
            let (t, _) = app.ticket(&id).await?.ok_or("the ticket is gone".to_string())?;
            print(args.json, &t, || print_ticket(&t))?;
        }
    }
    Ok(())
}

/// How often `show --follow` says whether it's in step, if that stays the same
const STEP: Duration = Duration::from_secs(30);
/// How many times in a row it may be unable to look: its core is started again, if that ended
const MISSES: u32 = 5;

/// What's printed of a ticket that's followed. Its parts aren't: each is a ticket, told of by itself
#[derive(serde::Serialize)]
struct Followed<'a> {
    #[serde(flatten)]
    ticket: &'a Ticket,
    changes: &'a [Change],
}

/// `show --follow`: until it's stopped, or whoever reads it is gone
async fn follow(args: &Args) -> Result<(), String> {
    let app = start(args).await?;
    let mut follower = Follower::new(&app);
    // whether it was in step when that was last said, and when
    let mut said: Option<(bool, tokio::time::Instant)> = None;
    let mut misses = 0;
    loop {
        let look = match follower.look().await {
            Ok(look) => {
                misses = 0;
                look
            }
            Err(e) if misses == MISSES => return Err(e),
            Err(_) => {
                misses += 1;
                Look::default()
            }
        };
        let mut lines = Vec::new();
        for (ticket, changes) in &look.tickets {
            lines.push(serde_json::to_string(&Followed { ticket, changes }).map_err(|e| e.to_string())?);
        }
        // after the tickets: once it's said to be in step, they've all been told
        if said.is_none_or(|(was, at)| was != look.in_step || at.elapsed() >= STEP) {
            lines.push(format!("{{\"in_step\":{}}}", look.in_step));
            said = Some((look.in_step, tokio::time::Instant::now()));
        }
        if !tell(&lines) {
            return Ok(());
        }
        tokio::time::sleep(EVERY).await;
    }
}

/// Print these, and answer whether anyone is there to read them
fn tell(lines: &[String]) -> bool {
    let mut out = std::io::stdout().lock();
    lines.iter().try_for_each(|l| writeln!(out, "{l}")).and_then(|_| out.flush()).is_ok()
}

/// Why a command that has written something is still here
const WRITTEN: &str = "it's written, but no other node has said it has it. It's kept here, and goes out with a later command";

/// What's said of an answer, or a change, from a home that others may have more than
const BEHIND: &str = "this home hasn't caught up with the other nodes";
const LONE: &str = "no other node is up here";

/// Wait until another node has an event of a project: one with this key, or any if none
async fn reach(app: &App, project: &str, event: &str, whose: Option<&str>) -> Result<(), String> {
    while !app.reached(project, event, whose).await? {
        tokio::time::sleep(POLL).await;
    }
    Ok(())
}

/// Make done each unfinished ticket that has a PR merged and none still open, of these or of all,
/// saying so in a comment. Both are signed by me, or the coordinator, so only the tickets whoever signs runs
async fn merged(app: &App, args: &Args, now: &impl Fn(&str)) -> Result<(), Failed> {
    let projects = app.projects().await?;
    let project = args.project.as_deref().map(|p| find_project(&projects, p)).transpose()?;
    let mut tickets = app.tickets().await?;
    let named: Vec<String> = args.words.iter().map(|w| find_ticket(&tickets, w).map(|t| t.id.clone())).collect::<Result<_, _>>()?;
    tickets.retain(|t| !finished(&t.status) && (named.is_empty() || named.contains(&t.id)) && project.is_none_or(|p| p.id == t.project_id));
    sort(&mut tickets);
    let mut linking = Vec::new();
    for t in tickets {
        let changes = app.changes(&t.id).await?;
        let prs = prs(since_finished(&changes));
        if !prs.is_empty() {
            linking.push((t, prs));
        }
    }
    now("asking gh about the PRs. Nothing was written");
    let said = ask_all(linking.iter().flat_map(|(_, prs)| prs.clone()).collect::<BTreeSet<_>>()).await;

    let (mut done, mut failed) = (Vec::new(), 0);
    for (t, prs) in &linking {
        let (mut merged, mut open, mut unknown) = (Vec::new(), Vec::new(), false);
        for pr in prs {
            match said.get(pr) {
                Some(Ok(Pr::Merged(by))) => merged.push(format!("{pr} was merged{}", by.as_ref().map_or(String::new(), |b| format!(" by {b}")))),
                Some(Ok(Pr::Open)) => open.push(pr.as_str()),
                Some(Ok(Pr::Closed)) => {}
                other => {
                    let why = other.and_then(|r| r.as_ref().err()).map_or("gh didn't answer", |e| e);
                    eprintln!("ntwk-tickets: {} is left as it is: {pr}: {}", t.name, line(why));
                    unknown = true;
                }
            }
        }
        if unknown {
            failed += 1;
            continue;
        }
        if merged.is_empty() {
            continue;
        }
        if !open.is_empty() {
            eprintln!("ntwk-tickets: {} isn't done yet: still open: {}", t.name, open.join(", "));
            continue;
        }
        let p = projects.iter().find(|p| p.id == t.project_id);
        let mut may = [Some(&t.reporter), t.assignee.as_ref(), p.map(|p| &p.author)].into_iter().flatten().chain(p.iter().flat_map(|p| &p.managers));
        if !may.any(|k| k == app.writer()) {
            eprintln!("ntwk-tickets: {} has its PRs merged, but isn't {}'s to make done: only its reporter, its assignee, and the project's creator and managers may", t.name, who(app.writer()));
            continue;
        }
        others_up(app, &t.project_id, &t.project).await?;
        now(WRITTEN);
        // the reason first: if this stops between the two, the next time still finds it to do
        let why = app.comment(&t.id, &format!("Done, by `ntwk-tickets merged`:\n{}", merged.join("\n"))).await?;
        reach(app, &t.project_id, &why, None).await?;
        let status = app.set_status(&t.id, "done").await?;
        reach(app, &t.project_id, &status, None).await?;
        done.extend(app.ticket(&t.id).await?.map(|(t, _)| t));
    }
    print(args.json, &done, || done.iter().for_each(print_ticket))?;
    match failed {
        0 => Ok(()),
        n => Err(format!("couldn't ask about the PRs of {n} of the tickets").into()),
    }
}

/// Another node of mine is up: only they take up a project that's new
async fn mine_up(app: &App) -> Result<(), Failed> {
    if app.connected().await?.iter().any(|p| p.key == app.key()) {
        return Ok(());
    }
    Err(Failed::Alone("no other node of yours is up here".to_string()))
}

/// Another node with this project is up
async fn others_up(app: &App, id: &str, name: &str) -> Result<(), Failed> {
    if app.connected().await?.iter().any(|p| p.projects.iter().any(|x| x == id)) {
        return Ok(());
    }
    Err(Failed::Alone(format!("no other node with {} is up here", line(name))))
}

/// A key said whole, or `me`
fn key(k: &str, me: &str) -> Result<String, String> {
    match k.to_ascii_lowercase() {
        k if k == "me" => Ok(me.to_string()),
        k if k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(k),
        _ => Err(format!("{k} isn't a key: 64 hex")),
    }
}

/// A member said by their key, its start, or `me`
fn member<'a>(members: &'a [String], k: &str, me: &str) -> Result<&'a String, Unfound> {
    find_key(members, if k == "me" { me } else { k })
}

// ── answers ─────────────────────────────────────────────────────────────────

fn print(json: bool, v: &(impl serde::Serialize + ?Sized), table: impl FnOnce()) -> Result<(), String> {
    if json {
        println!("{}", serde_json::to_string_pretty(v).map_err(|e| e.to_string())?);
    } else {
        table();
    }
    Ok(())
}

/// Others' words, as this terminal should have them: nothing that moves its cursor or the like
fn plain(x: &str) -> String {
    x.chars().map(|c| if c.is_control() && c != '\n' && c != '\t' { '\u{fffd}' } else { c }).collect()
}

/// The same, on one line
fn line(x: &str) -> String {
    plain(x).replace(['\n', '\t'], " ")
}

/// A plan's id, short: a review names it by this
fn plan_name(id: &str) -> &str {
    &id[..id.len().min(12)]
}

/// Others' words, set in under who said them
fn inset(x: &str) -> String {
    format!("  {}", plain(x).replace('\n', "\n  "))
}

/// A key, short
fn who(key: &str) -> &str {
    &key[..key.len().min(8)]
}

fn print_project(p: &Project) {
    println!("{}  {}  {} tickets", line(&p.name), p.id, p.tickets);
    for m in &p.members {
        let what = if *m == p.author { ", its creator" } else if p.managers.contains(m) { ", a manager" } else { "" };
        println!("  member {m}{what}");
    }
}

fn print_ticket(t: &Ticket) {
    println!("{}  {:<11}  {}  {:<8}  {}", t.name, t.status, line(&t.project), t.assignee.as_deref().map_or("-", who), line(&t.title));
}

async fn projects(app: &App, json: bool) -> Result<(), String> {
    let mut projects = app.projects().await?;
    projects.retain(|p| p.here);
    projects.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    print(json, &projects, || projects.iter().for_each(print_project))
}

async fn ls(app: &App, args: &Args) -> Result<(), Failed> {
    let projects = app.projects().await?;
    let project = args.project.as_deref().map(|p| find_project(&projects, p)).transpose()?;
    let assignee = match args.assignee.as_deref() {
        None => None,
        Some("me") => Some(app.key().to_string()),
        Some(k) if k.len() >= 6 && k.bytes().all(|b| b.is_ascii_hexdigit()) => Some(k.to_ascii_lowercase()),
        Some(k) => return Err(format!("{k} isn't a key, or the start of one").into()),
    };
    let mut tickets = app.tickets().await?;
    let parent = args.parent.as_deref().map(|p| find_ticket(&tickets, p).cloned()).transpose()?;
    tickets.retain(|t| {
        parent.as_ref().is_none_or(|p| child_of(t, p))
            && project.is_none_or(|p| p.id == t.project_id)
            && args.status.as_ref().is_none_or(|s| *s == t.status)
            && assignee.as_ref().is_none_or(|k| t.assignee.as_ref().is_some_and(|a| a.starts_with(k)))
    });
    sort(&mut tickets);
    print(args.json, &tickets, || tickets.iter().for_each(print_ticket))?;
    Ok(())
}

fn sort(tickets: &mut [Ticket]) {
    let rank = |t: &Ticket| STATUSES.iter().position(|s| *s == t.status);
    tickets.sort_by(|a, b| (&a.project, rank(a), &a.id).cmp(&(&b.project, rank(b), &b.id)));
}

/// Whether a ticket is part of this one: it says so, and they're of one project
fn child_of(t: &Ticket, parent: &Ticket) -> bool {
    t.parent.as_ref() == Some(&parent.id) && t.project_id == parent.project_id
}

/// A ticket, with what happened to it
#[derive(serde::Serialize)]
struct Whole {
    #[serde(flatten)]
    ticket: Ticket,
    /// the tickets that are part of it
    children: Vec<Ticket>,
    changes: Vec<Change>,
}

async fn show(app: &App, name: &str, json: bool) -> Result<(), Failed> {
    let mut tickets = app.tickets().await?;
    let (ticket, changes) = app.ticket(&find_ticket(&tickets, name)?.id).await?.ok_or("the ticket is gone".to_string())?;
    let parent = tickets.iter().find(|p| child_of(&ticket, p)).cloned();
    tickets.retain(|t| child_of(t, &ticket));
    sort(&mut tickets);
    let whole = Whole { ticket, children: tickets, changes };
    print(json, &whole, || {
        let t = &whole.ticket;
        println!("{}  {}", t.name, line(&t.title));
        println!("{} in {}, by {}, {}", t.status, line(&t.project), who(&t.reporter), t.assignee.as_deref().map_or("for no one".to_string(), |a| format!("for {}", who(a))));
        if let Some(o) = &t.owner {
            println!("opened by {}, a runner of {}", who(&t.reporter), who(o));
        }
        if let Some(w) = &t.was {
            println!("t-{} before it was moved", &w[..12]);
        }
        if let Some(p) = &parent {
            println!("part of {}  {}", p.name, line(&p.title));
        }
        if let Some(p) = &t.plan {
            let targets = whole.changes.iter().find(|c| c.id == *p).map_or(String::new(), |c| line(&c.targets.join(", ")));
            println!("plan {} for {targets}: {}", plan_name(p), t.verdict.as_deref().unwrap_or("not reviewed yet"));
        }
        if !t.body.is_empty() {
            println!("\n{}", plain(&t.body));
        }
        if !whole.children.is_empty() {
            println!("\nits parts:");
            for c in &whole.children {
                print!("  ");
                print_ticket(c);
            }
        }
        for c in &whole.changes {
            let by = who(&c.author);
            match c.kind.as_str() {
                "status" => println!("\n{by} made it {}", c.text),
                "assign" => println!("\n{by} gave it to {}", who(&c.text)),
                "link" => println!("\n{by} linked {}", line(&c.text)),
                "plan" => println!("\n{by} planned it, for {}, as {}:\n{}", line(&c.targets.join(", ")), plan_name(&c.id), inset(&c.text)),
                "plan-review" => {
                    println!("\n{by} reviewed the plan {}: {}", plan_name(c.plan.as_deref().unwrap_or("")), c.verdict.as_deref().unwrap_or(""));
                    if !c.text.trim().is_empty() {
                        println!("{}", inset(&c.text));
                    }
                }
                _ => println!("\n{by} said:\n{}", inset(&c.text)),
            }
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(a: &Args) -> Vec<&str> {
        a.words.iter().map(|w| w.as_str()).collect()
    }

    #[test]
    fn options_go_before_a_body_or_a_comment_which_keeps_its_own() {
        let a = parse("new", &["p", "--timeout", "5", "title", "--json", "the", "--status", "flag"]).unwrap();
        assert_eq!((a.timeout, a.json, words(&a)), (Duration::from_secs(5), true, vec!["p", "title", "the", "--status", "flag"]));
        let a = parse("comment", &["--json", "t-123456", "see", "--json", "--", "x"]).unwrap();
        assert_eq!((a.json, words(&a)), (true, vec!["t-123456", "see", "--json", "--", "x"]));
        assert_eq!(words(&parse("comment", &["t-123456", "--", "--json is broken"]).unwrap()), ["t-123456", "--json is broken"]);
        let a = parse("ls", &["--project", "p", "--status", "done", "--assignee", "me"]).unwrap();
        assert_eq!((a.project.as_deref(), a.status.as_deref(), a.assignee.as_deref()), (Some("p"), Some("done"), Some("me")));
        let a = parse("comment", &["--as", "runner", "t-123456", "it's", "--as", "it was"]).unwrap();
        assert_eq!((a.signs, words(&a)), (Signs::Runner, vec!["t-123456", "it's", "--as", "it was"]));
        let a = parse("new", &["--as", "runner", "p", "title", "it", "--as", "was"]).unwrap();
        assert_eq!((a.signs, words(&a)), (Signs::Runner, vec!["p", "title", "it", "--as", "was"]));
        let a = parse("plan", &["--as", "runner", "--target", "a", "--target", "b.c", "t-123456", "use", "--target", "c"]).unwrap();
        assert_eq!((a.signs, a.targets.as_slice(), words(&a)), (Signs::Runner, &["a".to_string(), "b.c".to_string()][..], vec!["t-123456", "use", "--target", "c"]));
        let a = parse("review", &["t-123456", "abcdef", "changes", "--as", "runner", "the", "--json", "one"]).unwrap();
        assert_eq!((a.signs, a.json, words(&a)), (Signs::Runner, false, vec!["t-123456", "abcdef", "changes", "the", "--json", "one"]));
        assert!(parse("review", &["t-123456", "abcdef", "approve"]).is_ok());
        let a = parse("merged", &["--project", "p", "t-123456", "t-654321"]).unwrap();
        assert_eq!((a.project.as_deref(), words(&a)), (Some("p"), vec!["t-123456", "t-654321"]));
        for (command, args) in [("me", vec![]), ("ls", vec![]), ("merged", vec![]), ("new", vec!["p", "title"]), ("status", vec!["t-123456", "done"]), ("project", vec!["add", "p", "k"])] {
            let all = [vec!["--as", "coordinator"], args].concat();
            assert_eq!(parse(command, &all).unwrap().signs, Signs::Coordinator, "{command}");
        }
        assert!(parse("project", &["add", "--all", "k"]).unwrap().all);
        assert!(parse("show", &["--follow", "--json"]).unwrap().follow);
        assert_eq!(parse("new", &["--parent", "t-123456", "p", "title"]).unwrap().parent.as_deref(), Some("t-123456"));
    }

    #[test]
    fn what_a_command_cannot_mean_is_refused() {
        for (command, args) in [
            ("ls", vec!["x"]),
            ("ls", vec!["--status", "finished"]),
            ("ls", vec!["--project"]),
            ("projects", vec!["--status", "done"]),
            ("project", vec![]),
            ("project", vec!["new"]),
            ("project", vec!["add", "p"]),
            ("project", vec!["rename", "p", "q"]),
            ("new", vec!["p"]),
            ("show", vec![]),
            ("status", vec!["t-123456", "finished"]),
            ("comment", vec!["t-123456"]),
            ("link", vec!["t-123456", "a", "b"]),
            ("status", vec!["t-123456", "done", "--timeout", "0"]),
            ("assign", vec!["--as", "runner", "t-123456", "me"]),
            ("merged", vec!["--as", "runner"]),
            ("me", vec!["--as", "runner"]),
            ("project", vec!["add", "k"]),
            ("project", vec!["add", "--all", "p", "k"]),
            ("project", vec!["remove", "--all", "k"]),
            ("comment", vec!["--as", "me", "t-123456", "hi"]),
            ("show", vec!["--parent", "t-123456", "t-654321"]),
            ("show", vec!["--follow"]),
            ("show", vec!["--follow", "--json", "t-123456"]),
            ("show", vec!["--follow", "--json", "--timeout", "5"]),
            ("ls", vec!["--follow", "--json"]),
            ("plan", vec!["t-123456", "do it"]),
            ("plan", vec!["--target", "a", "t-123456"]),
            ("plan", vec!["--target", "~/work/a", "t-123456", "do it"]),
            ("plan", vec!["--target", "a@main", "t-123456", "do it"]),
            ("plan", vec!["--target", "a,b", "t-123456", "do it"]),
            ("plan", vec!["--target", "a b", "t-123456", "do it"]),
            ("plan", vec!["--target", "a#12", "t-123456", "do it"]),
            ("plan", vec!["--target", "..", "t-123456", "do it"]),
            ("plan", vec!["--target", "", "t-123456", "do it"]),
            ("comment", vec!["--target", "a", "t-123456", "hi"]),
            ("review", vec!["t-123456", "approve"]),
            ("review", vec!["t-123456", "abcdef", "fine"]),
            ("review", vec!["t-123456", "abcdef", "changes"]),
            ("review", vec!["t-123456", "abcdef", "ask", " "]),
        ] {
            assert!(parse(command, &args).is_err(), "{command} {args:?}");
        }
    }
}
