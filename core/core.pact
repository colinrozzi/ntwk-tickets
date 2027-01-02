// The tickets core: one actor, this entry composed with tickets-rules (projects and tickets),
// ntwk-sync (the protocol), ntwk-peers (its connections), ntwk-causal (events after their parents), ntwk-client (the node) and ntwk-accepting. The
// entry owns the actor's surface: the interface front ends call (ntwk:tickets/core), the one its host
// calls (ntwk:tickets/peers), and Theater's callbacks for its sync connections and its node's watch.

record channel-accept {
    accepted: bool,
    message: option<list<u8>>,
}

// tickets-rules' (rules/rules.pact)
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

// the tickets that something happened to after a moment, and the moment it's as of
record news {
    now: u64,
    tickets: list<whole>,
}

record stored-event {
    id: string,
    scopes: list<string>,
}

record noted {
    // the new events, for ntwk-sync to push
    events: list<stored-event>,
    // the sync policy changed (a project arrived, or its members changed): ntwk-sync should refresh
    policy: bool,
    // why the events it tells of couldn't be read, if so. They won't be told of again, so these rules
    // lack them until they're set up afresh
    failed: option<string>,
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

// how far this has caught up with the nodes it's connected to
record step {
    // how many those are, also one it's still connecting to
    peers: u32,
    // the ones that have shown their key
    met: u32,
    // the ones of those that nothing syncs with, and perhaps never will, so they can't be asked
    unasked: u32,
    // all the others have shown their key, this has all they had, and the rules have been told of all of it
    whole: bool,
    // as in heard: while either changes, more is coming
    events: u64,
    unread: u64,
    // how often something came from the ones it isn't in step with yet. While that changes, they're at it: a peer
    // that's sent a lot says as it goes that it has dealt with some of it, and only then answers
    came: u64,
}

// ntwk-peers' (../ntwk/peers/peers.pact)
record peer {
    conn: string,
    // its key, once it proved it
    key: option<string>,
    initiator: bool,
    // the scopes active on the connection
    scopes: list<string>,
}

// a peer, for its host: its key ("" until it has proved it), and the projects syncing with it
record connected {
    key: string,
    projects: list<string>,
}

// what a call did
record done {
    // how many messages it sent
    sent: u32,
    // the connections it dropped, for an app that keeps something by connection: they're gone, on-close or not
    dropped: list<string>,
}

// a peer to stay connected to
record address {
    address: string,
    // its connection, or the first connect to it while that's under way, as in peers
    conn: option<string>,
}

imports {
    theater:simple/self {
        log: func(msg: string),
        self: func() -> string,
        panic: func(reason: string) -> result<_, string>,
    }
    theater:simple/message-server-host {
        register: func() -> result<_, string>,
    }
    ntwk:tickets/rules {
        setup: func(node: string, watcher: string) -> result<string, string>,
        me: func() -> string,
        as-coordinator: func() -> result<string, string>,
        writer: func() -> string,
        projects: func() -> list<project>,
        tickets: func() -> list<ticket>,
        changes: func(ticket: string) -> result<list<change>, string>,
        changed: func(after: u64) -> news,
        start: func(name: string, members: list<string>) -> result<string, string>,
        add: func(project: string, key: string) -> result<string, string>,
        remove: func(project: string, key: string) -> result<string, string>,
        manager: func(project: string, key: string) -> result<string, string>,
        open: func(project: string, title: string, body: string, parent: string, as-runner: bool) -> result<string, string>,
        status: func(ticket: string, status: string, as-runner: bool) -> result<string, string>,
        assign: func(ticket: string, key: string) -> result<string, string>,
        comment: func(ticket: string, text: string, as-runner: bool) -> result<string, string>,
        link: func(ticket: string, ref: string, as-runner: bool) -> result<string, string>,
        plan: func(ticket: string, targets: list<string>, text: string, as-runner: bool) -> result<string, string>,
        review: func(ticket: string, plan: string, verdict: string, text: string, as-runner: bool) -> result<string, string>,
        join: func(project: string, via: string) -> result<_, string>,
        noted: func(message: list<u8>) -> noted,
        held: func(id: string) -> bool,
        heard: func() -> heard,
        begun: func(scopes: list<string>) -> list<string>,
        shared: func(key: string) -> list<string>,
    }
    ntwk:peers/connections {
        setup: func(listen: string) -> result<_, string>,
        add-peer: func(address: string) -> bool,
        tick: func() -> bool,
        addresses: func() -> list<address>,
        peers: func() -> list<peer>,
        accepted: func(conn: string) -> result<done, string>,
        connected: func(conn: string, outcome: result<_, string>) -> result<done, string>,
        received: func(conn: string, data: list<u8>) -> done,
        closed: func(conn: string) -> bool,
        stored: func(events: list<stored-event>) -> done,
        refresh: func() -> done,
        send: func(conn: string, data: list<u8>) -> done,
        drop: func(conn: string, why: string) -> done,
    }
}

exports {
    theater:simple/actor.init: func(config: value) -> result<_, string>,

    // for front ends: see rules.pact
    ntwk:tickets/core.me: func() -> result<string, string>,
    // the key that signs: mine, or the coordinator's
    ntwk:tickets/core.writer: func() -> result<string, string>,
    ntwk:tickets/core.projects: func() -> result<list<project>, string>,
    ntwk:tickets/core.tickets: func() -> result<list<ticket>, string>,
    ntwk:tickets/core.changes: func(ticket: string) -> result<list<change>, string>,
    // the tickets that something happened to since this answered `after` (0: all there are). Another core, as one
    // that's started again, counts from 0 again
    ntwk:tickets/core.changed: func(after: u64) -> result<news, string>,
    ntwk:tickets/core.start: func(name: string, members: list<string>) -> result<string, string>,
    ntwk:tickets/core.add: func(project: string, key: string) -> result<string, string>,
    ntwk:tickets/core.remove: func(project: string, key: string) -> result<string, string>,
    ntwk:tickets/core.manager: func(project: string, key: string) -> result<string, string>,
    ntwk:tickets/core.open: func(project: string, title: string, body: string, parent: string, as-runner: bool) -> result<string, string>,
    ntwk:tickets/core.status: func(ticket: string, status: string, as-runner: bool) -> result<string, string>,
    ntwk:tickets/core.assign: func(ticket: string, key: string) -> result<string, string>,
    ntwk:tickets/core.comment: func(ticket: string, text: string, as-runner: bool) -> result<string, string>,
    ntwk:tickets/core.link: func(ticket: string, ref: string, as-runner: bool) -> result<string, string>,
    ntwk:tickets/core.plan: func(ticket: string, targets: list<string>, text: string, as-runner: bool) -> result<string, string>,
    ntwk:tickets/core.review: func(ticket: string, plan: string, verdict: string, text: string, as-runner: bool) -> result<string, string>,
    ntwk:tickets/core.join: func(project: string, via: string) -> result<_, string>,
    // whether a peer (with this key, or any if it's "") holds this event of a project: ask until so
    ntwk:tickets/core.reached: func(project: string, id: string, key: string) -> result<bool, string>,
    // whether this has all that its peers have: ask until it's whole. `afresh`: what they have by now, and not
    // by when it was last asked afresh
    ntwk:tickets/core.in-step: func(afresh: bool) -> result<step, string>,

    // for its host: once, the node and where to listen for peers (answers my key); then peers
    ntwk:tickets/peers.setup: func(node: string, listen: string) -> result<string, string>,
    // after that: sign everything with the key ntwk-coordinator, not mine (answers it)
    ntwk:tickets/peers.as-coordinator: func() -> result<string, string>,
    ntwk:tickets/peers.add-peer: func(address: string) -> result<_, string>,
    ntwk:tickets/peers.tick: func() -> result<_, string>,
    ntwk:tickets/peers.connected: func() -> result<list<connected>, string>,
    ntwk:tickets/peers.status: func() -> result<string, string>,

    theater:simple/tcp-client.handle-connection: func(connection-id: string) -> result<_, string>,
    theater:simple/tcp-client.handle-connection-transfer: func(connection-id: string) -> result<_, string>,
    theater:simple/tcp-client.on-connect: func(connection-id: string, outcome: result<_, string>) -> result<_, string>,
    theater:simple/tcp-client.on-data: func(connection-id: string, data: list<u8>) -> result<_, string>,
    theater:simple/tcp-client.on-close: func(connection-id: string, reason: string) -> result<_, string>,

    theater:simple/message-server-client.handle-send: func(message: list<u8>) -> result<_, string>,
    theater:simple/message-server-client.handle-request: func(request-id: string, message: list<u8>) -> result<option<list<u8>>, string>,
    theater:simple/message-server-client.handle-channel-open: func(channel-id: string, message: list<u8>) -> result<channel-accept, string>,
    theater:simple/message-server-client.handle-channel-message: func(channel-id: string, message: list<u8>) -> result<_, string>,
    theater:simple/message-server-client.handle-channel-close: func(channel-id: string) -> result<_, string>,
}
