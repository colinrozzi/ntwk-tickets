// The rules of projects and tickets: what their events say, which of them count, the order they're
// in, and who they sync with. A package: the tickets core links it with ntwk-sync (to which it
// gives ntwk:sync/app), ntwk-causal (which hands it events after their parents), ntwk-client (its
// node) and ntwk-accepting (what it accepts).
//
// A project is a ntwk: its genesis says what it is, and all that happens in it, its tickets too, is an
// event of it. These rules are a state machine over that: they take the ntwk any signed event can
// arrive in, and accept the ones that count. The bodies (an <id> is `sha256:` and 64 hex, a <key>
// `ed25519:` and 64 hex):
//
//   kind project\nname <name>\nmember <key>\n...nonce <n>\n    the genesis: its author, the project's
//                                                          creator, is a member too
//   kind add\nkey <key>\n                                   a member adds a member
//   kind remove\nkey <key>\n                                a member removes a member
//   kind manager\nkey <key>\n                               the creator names a member a manager
//
//   kind ticket\n[parent-ticket <id>\n][owner <key>\n]title <title>\nnonce <n>\n\n<body>
//                                                          by any member. The ticket's id is this
//                                                          event's; <parent-ticket>: the ticket it's
//                                                          part of; <owner>: whose runner opened it,
//                                                          if one did
//   kind status\nticket <id>\nstatus <status>\n              open, in-progress, done or closed
//   kind assign\nticket <id>\nkey <key>\n                    who does it: a member
//   kind comment\nticket <id>\n\n<text>                      by any member
//   kind link\nticket <id>\nref <ref>\n                      by any member
//   kind plan\nticket <id>\ntarget <repo>\n...\n\n<text>    how to do it, by any member: one or more
//                                                          targets, the repos it changes, each by its
//                                                          name (1 to 64 letters, digits, -, _ and ., not
//                                                          starting with -, and not . or ..: no path, which
//                                                          is one machine's), and a text
//   kind plan-review\nticket <id>\nplan <id>\nverdict <verdict>\n\n<text>
//                                                          what a member makes of a plan of that
//                                                          ticket: approve, changes or ask; with a
//                                                          text or none
//
// A status or an assign is by the ticket's reporter, its assignee, the project's creator or a manager.
//
// What counts is judged by what its author had seen, the events it descends from, and nothing else: its
// author was a member then, might write that then, and the ticket it names, and the plan, was there. So every node
// judges it alike, whenever it arrives, and once: nothing that comes later changes it. What a member
// said stays when they go, and what they write having seen that they're out doesn't count.
// Being removed ends being a manager too; whoever adds them again doesn't make them one.
//
// What's accepted is a graph as well, the input's without the rest: an accepted event follows its
// parents, or, for one that doesn't count, that one's nearest ancestors that do. The order is this
// graph's, by depth (the genesis 0, any other one more than the deepest it follows), then id. The last
// status in that order is a ticket's status, the last assign its assignee, and the last add or remove of a
// key says whether it's a member. The last plan is a ticket's plan, and it's approved if any review of that one
// says approve, whatever the others say and whenever; else it stands as the last one says. A review of another
// plan says nothing of it, wherever it is in the order. A new event's parents are this graph's heads (what
// nothing accepted follows), so it descends from all its author has seen that counts.
//
// What's accepted is written, too, as a ntwk of this node's own (ntwk's accepting/README.md): an event for
// each accepted one, that names it and follows the accepts of what that follows. So others can read what
// counts without these rules. It's signed with the node's key, for which ntwk-me vouches. Every node writes
// its own, the same but for that key, and none is synced: whoever has a project works it out.
//
// ntwk-causal is told of a project's own events only, so one that names a parent that's in another
// ntwk waits for it on every node, and counts on none.
//
// A ticket's parent-ticket isn't judged: it's kept as it was written, and a ticket's children are the
// ones of its own project that name it.
//
// A ticket that was moved here from before projects were ntwks (src/migrate.rs) also says `was <id>`:
// the id it had then, which people and other apps may still call it by.
//
// Everything is signed with my key, ntwk-me, but what a runner says for one of its agents (a comment,
// a link or a new ticket), which is signed with the runner's own, ntwk-runner. It's judged as any key's is, so
// the runner's must be a member. It syncs as mine: only events are signed with the runner's key.
//
// Or everything is signed with ntwk-coordinator, the key of the agent that coordinates the others for
// me, so its words aren't taken for mine (as-coordinator). It's judged as any key's is too. It syncs
// as mine, so a project it starts has me as a member.
//
// A project syncs whole, under its id: with the nodes of its members (whose node key is their author
// key, ntwk-me), and, one being joined, with the key it was joined through until its genesis arrives.
//
// Ids and keys are named with their algorithm in events and by the node. The protocol wants bare hex,
// and front ends are given it (people type and read them): both take these exports, so ids and keys are
// 64 hex in all of them.

record project {
    id: string,
    name: string,
    // its creator
    author: string,
    members: list<string>,
    // the members its creator has named managers
    managers: list<string>,
    tickets: u32,
    // false while it's being joined and its genesis hasn't arrived
    here: bool,
}

record ticket {
    id: string,
    // the id it had before it was moved to this format, or ""
    was: string,
    // its project's id
    project: string,
    // the ticket it's part of, by id, or "" for none
    parent: string,
    title: string,
    body: string,
    // who opened it
    reporter: string,
    // whose runner opened it: a key, or "" if its reporter isn't a runner. It says so, and gives no rights
    owner: string,
    // a key, or "" for no one
    assignee: string,
    // open, in-progress, done or closed
    status: string,
    // the last of its plans, by id, or "" for none
    plan: string,
    // how that plan stands: approve, if any review of it says so; else what the last one says, changes or
    // ask; or "" while there's none. So a newer plan isn't approved until a review of it says so
    verdict: string,
    comments: u32,
    links: u32,
}

// what happened to a ticket after it was opened
record change {
    id: string,
    author: string,
    // status, assign, comment, link, plan or plan-review
    kind: string,
    // the status, the assignee's key, what was said (also in a plan or a review), or what it links to
    text: string,
    // a plan's: the repos it changes, by name
    targets: list<string>,
    // a plan-review's: the plan, by id, and approve, changes or ask. "" for any other
    plan: string,
    verdict: string,
    parents: list<string>,
    depth: u32,
}

// a ticket and its changes, as of one moment
record whole {
    ticket: ticket,
    changes: list<change>,
}

// the tickets that something happened to after a moment, and the moment it's as of: a count of the times these
// rules learned of events, from 0 each time they're set up
record news {
    now: u64,
    tickets: list<whole>,
}

// ntwk-sync's (../ntwk/sync/package/sync.pact)
record stored-event {
    id: string,
    scopes: list<string>,
}

record fingerprint {
    sum: string,
    count: u64,
}

record event-file {
    id: string,
    file: list<u8>,
}

// ntwk-client's (../ntwk/client/client.pact)
record event {
    id: string,
    author: string,
    sm: string,
    genesis: bool,
    parents: list<string>,
    body: list<u8>,
}

record stored {
    pos: u64,
    id: string,
    sm: string,
    author: string,
    parents: list<string>,
}

record notification {
    watch: string,
    stored: list<stored>,
}

record node-key {
    name: string,
    key: string,
}

record accepted {
    event: string,
    follows: list<string>,
}

// ntwk-causal's (../ntwk/causal/package/causal.pact), whose `event` this is
record given {
    id: string,
    ntwk: string,
    parents: list<string>,
    waits-for: option<list<string>>,
}

record place {
    depth: u32,
    id: string,
}

record waiting {
    id: string,
    parents: list<string>,
}

// what tells the core that it's in step with a peer (core/src/lib.rs, in_step)
record heard {
    // how many events these rules have, of every ntwk that syncs
    events: u64,
    // how many the node took from peers that these rules have yet to be told of
    unread: u64,
    // how many it took in all
    admitted: u64,
    // the starts of a scope's own id that it was listed under since this was last asked: a peer that was asked
    // for it under one has answered
    listed: list<string>,
}

// what a watch notification changed
record noted {
    // the new events, for ntwk-sync to push
    events: list<stored-event>,
    // who syncs what changed (a project arrived, or its members changed): ntwk-sync should
    // refresh, and connections with more than they should have now be closed
    policy: bool,
    // why the events it tells of couldn't be read, if so. They won't be told of again, so these rules
    // lack them until they're set up afresh
    failed: option<string>,
}

imports {
    theater:simple/self {
        log: func(msg: string),
    }
    theater:simple/keys {
        key-new: func(name: string) -> result<string, string>,
        public: func(name: string) -> result<string, string>,
        sign: func(name: string, data: list<u8>) -> result<string, string>,
    }
    theater:simple/random {
        random-u64: func() -> u64,
    }
    ntwk:client/node {
        use: func(node: string) -> result<_, string>,
        key: func(name: string) -> result<string, string>,
        publish: func(key: string, sm: option<string>, parents: list<string>, body: list<u8>) -> result<string, string>,
        admit: func(file: list<u8>) -> result<string, string>,
        files: func(ids: list<string>) -> result<list<event-file>, string>,
        events: func(ids: list<string>) -> result<list<event>, string>,
        watch: func(watcher: string, sms: option<list<string>>, since: option<u64>) -> result<string, string>,
        unwatch: func(watch: string) -> result<_, string>,
    }
    ntwk:client/identity {
        node-key: func() -> result<node-key, string>,
        vouch: func(person: string) -> result<list<u8>, string>,
    }
    // ntwk-accepting's (../ntwk/accepting/package/accepting.pact)
    ntwk:accepting/output {
        accept: func(input: string, rules: string, events: list<accepted>) -> result<string, string>,
        id: func(input: string, rules: string) -> result<string, string>,
        accepted: func(input: string, rules: string) -> result<list<string>, string>,
    }
    // ntwk-causal's (../ntwk/causal/package/causal.pact)
    ntwk:causal/delivery {
        take: func(ntwk: string, events: list<given>) -> list<place>,
        delivered: func(ntwk: string, start: option<place>) -> list<place>,
        heads: func(ntwk: string) -> list<string>,
        waiting: func(ntwk: string) -> list<waiting>,
        missing: func(ntwk: string) -> list<string>,
    }
    ntwk:client/events {
        read: func(text: list<u8>) -> result<event, string>,
        notification: func(message: list<u8>) -> option<notification>,
    }
}

exports {
    // once: the node, and the actor its watch tells (by message: pass those to noted). Answers my key
    ntwk:tickets/rules.setup: func(node: string, watcher: string) -> result<string, string>,
    ntwk:tickets/rules.me: func() -> string,
    // sign everything from now on with the key ntwk-coordinator (if the app was given it), which is
    // made if there's none: answers it
    ntwk:tickets/rules.as-coordinator: func() -> result<string, string>,
    // the key that signs: the coordinator's then, or mine
    ntwk:tickets/rules.writer: func() -> string,
    ntwk:tickets/rules.projects: func() -> list<project>,
    // every ticket, of every project here
    ntwk:tickets/rules.tickets: func() -> list<ticket>,
    // a ticket's changes, in order
    ntwk:tickets/rules.changes: func(ticket: string) -> result<list<change>, string>,
    // all of them, after 0. Ask again with the `now` it answers, of these rules as they were set up then
    ntwk:tickets/rules.changed: func(after: u64) -> news,

    // Each writes an event and answers its id. Projects and tickets are named by their whole ids
    ntwk:tickets/rules.start: func(name: string, members: list<string>) -> result<string, string>,
    ntwk:tickets/rules.add: func(project: string, key: string) -> result<string, string>,
    ntwk:tickets/rules.remove: func(project: string, key: string) -> result<string, string>,
    // name a member a manager: only the project's creator may
    ntwk:tickets/rules.manager: func(project: string, key: string) -> result<string, string>,
    // parent: a ticket of the same project, or "". as-runner: signed with the key ntwk-runner (if the
    // app was given it), not mine, and says it's my runner's
    ntwk:tickets/rules.open: func(project: string, title: string, body: string, parent: string, as-runner: bool) -> result<string, string>,
    // as-runner: as for open, and it may if the ticket is assigned to it, as anyone may
    ntwk:tickets/rules.status: func(ticket: string, status: string, as-runner: bool) -> result<string, string>,
    ntwk:tickets/rules.assign: func(ticket: string, key: string) -> result<string, string>,
    // as-runner: as for open
    ntwk:tickets/rules.comment: func(ticket: string, text: string, as-runner: bool) -> result<string, string>,
    ntwk:tickets/rules.link: func(ticket: string, ref: string, as-runner: bool) -> result<string, string>,
    // targets: the repos it changes, by name
    ntwk:tickets/rules.plan: func(ticket: string, targets: list<string>, text: string, as-runner: bool) -> result<string, string>,
    // of a plan of that ticket, by its whole id. Only an approve may have no text
    ntwk:tickets/rules.review: func(ticket: string, plan: string, verdict: string, text: string, as-runner: bool) -> result<string, string>,

    // join a project I'm a member of, through a member's key
    ntwk:tickets/rules.join: func(project: string, via: string) -> result<_, string>,
    // a watch notification arrived
    ntwk:tickets/rules.noted: func(message: list<u8>) -> noted,
    // Has a peer shown it holds this event? Asking makes these rules look out for that: a peer
    // shows it by listing the event under its whole id, as the core asks it to (core/src/lib.rs)
    ntwk:tickets/rules.held: func(id: string) -> bool,
    ntwk:tickets/rules.heard: func() -> heard,
    // of these scopes, the ones whose genesis is here
    ntwk:tickets/rules.begun: func(scopes: list<string>) -> list<string>,
    // the projects synced with a peer that has this key
    ntwk:tickets/rules.shared: func(key: string) -> list<string>,

    ntwk:sync/app.key: func() -> string,
    ntwk:sync/app.sign: func(data: list<u8>) -> result<list<u8>, string>,
    ntwk:sync/app.nonce: func() -> string,
    ntwk:sync/app.knows: func(key: string) -> bool,
    ntwk:sync/app.offer: func(key: string) -> list<string>,
    ntwk:sync/app.take-up: func(key: string, scope: string) -> bool,
    ntwk:sync/app.ids: func(scope: string, prefix: string) -> list<string>,
    ntwk:sync/app.fingerprints: func(scope: string, prefixes: list<string>) -> list<fingerprint>,
    ntwk:sync/app.in-scopes: func(scopes: list<string>, ids: list<string>) -> list<string>,
    ntwk:sync/app.scopes-of: func(text: list<u8>) -> list<string>,
    ntwk:sync/app.get: func(ids: list<string>) -> list<event-file>,
    ntwk:sync/app.admit: func(file: list<u8>) -> result<string, string>,
}
