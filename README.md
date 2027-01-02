# ntwk-tickets

Tickets on ntwk: work that people and agents pick up, on every device of yours, with no server.
A project is a ntwk: it, its tickets and all that happens to them are signed events, which sync between
your nodes and the members' of the project.

```sh
./build.sh                                   # needs nix, nothing else (see Building)
target/release/ntwk-tickets keep             # a node that stays up, for the commands to sync with
```

and in another terminal, or a script, or an agent:

```sh
ntwk-tickets project new ntwk
ntwk-tickets new ntwk "Close idle connections" They stay open for good.   # t-3f9a2c  open  ntwk ...
ntwk-tickets assign t-3f9a2c me
ntwk-tickets status t-3f9a2c in-progress
ntwk-tickets comment t-3f9a2c It was the timer.
ntwk-tickets link t-3f9a2c https://github.com/colinrozzi/ntwk/pull/12
ntwk-tickets show t-3f9a2c
ntwk-tickets ls --project ntwk --status open --json
```

## Commands

| command | |
|---|---|
| `me` | your key, for someone to add you by |
| `projects` | the projects you have, and their members |
| `project new <name> [member...]` | start one; you're a member |
| `project add\|remove <project> <key>` | |
| `project add --all <key>` | to every project you're in; where it's a member already, nothing is written |
| `project manager <project> <key>` | a member who may run any of its tickets: for its creator to say |
| `project join <project id> <key>` | a project someone added you to, through a member's key |
| `new [--as runner] [--parent <ticket>] <project> <title> [body...]` | open a ticket, perhaps as part of another of the project |
| `ls [--project <p>] [--status <s>] [--assignee <key\|me>] [--parent <ticket>]` | |
| `show <ticket>` | with its parts, how its plan stands, and all that happened to it: its comments, links, plans, reviews, statuses and assignees |
| `show --follow --json` | every ticket, and each again whenever something happens to it, until it's stopped (see Following) |
| `status [--as runner] <ticket> <status>` | `open`, `in-progress`, `done` or `closed` |
| `assign <ticket> <key\|me>` | |
| `comment [--as runner] <ticket> <text...>` | as runner: signed by this machine's runner, for its agent (see Who signs) |
| `link [--as runner] <ticket> <url-or-ref>` | a PR, a branch, an agent, another ticket |
| `plan [--as runner] --target <repo>... <ticket> <text...>` | how to do it, and the repos that changes, by name (see Plans) |
| `review [--as runner] <ticket> <plan> <verdict> [text...]` | `approve`, `changes` or `ask`, of the plan with that id or its start, which `show` has; only `approve` needs no text |
| `merged [--project <p>] [<ticket>...]` | make the tickets whose PRs are merged `done` (see Done when it's merged) |
| `keep` | stay up, for the others to sync with |

Each is a node of its own for a moment: it takes a free home (locked, so any number run at once),
catches up with the nodes on this machine, does its one thing, waits until another node has it, and
exits. A change prints the ticket or project as it is after it. Setting what's so already writes nothing.

- `--json` prints the answer as JSON (`show`: the ticket, with its `children` and `changes`), and `--timeout <seconds>`
  is how long to wait, 60 if not said. `--as coordinator` has the agent that coordinates the others sign,
  not you (see Who signs). Options go before a body, a comment, or the text of a plan or a review, which is taken as it is;
  `--` ends them.
- Exit codes: 0 done; 1 it failed, and stderr says why; 2 asked wrongly; 3 no other node is up that has
  the project (for a new or joined one: that's yours), and nothing was written; 124 timed out, and stderr
  says at what. `projects`, `ls` and `show` answer with no other node up too, from what their home had read
  so far, which may not be all it has: they print it, say so on stderr, and exit 3, also if what they're asked for isn't
  among that.
- A command asks the other nodes whether it has all they have (see How it's put together), and waits while more comes. Once
  nothing has come for 5 s and it still hasn't all, or after 30 s, it goes on, and stderr says so: its answer may be
  old, what it writes follows only what had come, and a "no ticket" may only not have come yet. It exits as it
  would have otherwise: 3 is only for no other node, not for being behind.

Homes are in `$NTWK_TICKETS_HOME`, or `~/.local/share/ntwk-tickets`: `keep`, and `spare/1`, `spare/2`, ...
It signs with your key from `$NTWK_KEYS` (`~/.local/share/ntwk/keys`), and nodes on this machine find
each other in `$NTWK_PEERS/tickets` (`~/.local/share/ntwk/peers/tickets`).

## Projects and tickets

A project is a ntwk, by its genesis's id. The rules read its events, any of which may be signed by anyone,
and accept the ones that count:

| event | written by | says |
|---|---|---|
| `project` (the genesis) | anyone: they're its creator | name, members (keys); its creator is one too |
| `add`, `remove` | a member | a key |
| `manager` | the creator | a member's key |
| `ticket` | a member | title, body; the ticket it's part of, if any (`parent-ticket`); whose runner opened it, if one did (`owner`) |
| `status` | who runs the ticket | which ticket, and `open`, `in-progress`, `done` or `closed` |
| `assign` | who runs the ticket | which ticket, and who: a member's key (a person's, or a runner's for its agents) |
| `comment` | a member | which ticket, and text |
| `link` | a member | which ticket, and a PR, a branch, an agent, another ticket |
| `plan` | a member | which ticket, its targets (the repos it changes), and text |
| `plan-review` | a member | which ticket, which plan of it, `approve`, `changes` or `ask`, and text or none |

- **Who runs a ticket:** its reporter, its assignee, the project's creator and its managers. A runner is a
  member and none of those, unless a ticket is assigned to it. An `owner` is told, and may do no more for it.
  Being removed ends being a manager, and being added again doesn't make one.
- **Who may** is judged by what the writer had seen, the events theirs descends from: they were a member,
  and might do it, as of those. So if you give a ticket to someone else just as its assignee says `done`,
  both count, and no node differs. What someone said stays when they go; what they write once they've seen
  that they're out doesn't count; and being added later makes nothing count that didn't.
- **Order:** an event's parents are the project's heads (the accepted events nothing accepted yet follows),
  and every node orders the accepted events alike, by depth and then id. The last `status` in that order is
  the ticket's status everywhere, the last `assign` its assignee, and the last `add` or `remove` of a key
  says whether it's a member. Events may arrive in any order: ntwk-causal has each wait for its parents.
- **What counts is written too**, for whoever would read it without these rules: each node has, for each project,
  an accepting ntwk of its own, in its store beside the project. Its genesis names the project and the rules
  (`tickets 2`), and each other event names one that counts and follows the accepts of what that follows. It's
  signed with the node's key, for which you vouch, and isn't synced: every node writes the same, but for its key.
  Each start writes what's missing, so a store from before this gets it by itself. A node whose key isn't there
  works as ever, and writes it once the key is back.
  [ntwk's accepting/README.md](https://github.com/colinrozzi/ntwk/blob/main/accepting/README.md) has the format.
- **Names:** a ticket goes by the shortest start of its id that's its own, at least 6 hex
  characters, as git does with commits (`t-3f9a2c`). No numbering, so no node has to hand them
  out. A project goes by its name, or the start of its id if two share one. Commands take any longer
  start too. What's unique depends on what a node holds: a name that has become too short is refused
  with the ones it could mean. Commands and `--json` have ids and keys as bare hex, without the `sha256:` or
  `ed25519:` they have in events.
- **Parts:** a ticket says which it's part of when it's opened, and for good. The parent says nothing: its
  parts are the tickets of its project that name it. It isn't judged: one that isn't there takes nothing
  from the ticket.
- **Syncing:** a project syncs whole, so a thousand tickets in step cost one exchange. It syncs with its members'
  nodes, who prove their key, and your own nodes sync every project with each other. A removed member's
  node is sent their removal and then disconnected.
- **Joining:** they give you their key (`me`), you add them (`project add`), and they join through yours
  (`project join <project id> <your key>`), while a node of each is up.

The events' bodies are in [rules/rules.pact](rules/rules.pact).

## Plans

A ticket can say how it's to be done before anyone does it, and what someone made of that:

```sh
ntwk-tickets plan --as runner --target ntwk --target ntwk-chat t-3f9a2c "Close them in the syncer, ..."
ntwk-tickets show t-3f9a2c                                        # plan 81d0e4c2a7b3 for ntwk, ntwk-chat: not reviewed yet
ntwk-tickets review --as runner t-3f9a2c 81d0e4c2a7b3 changes "The chat has a timer of its own."
ntwk-tickets review t-3f9a2c 81d0e4c2a7b3 approve
```

- **A ticket is approved if any review of its last plan says `approve`.** Nobody sets that: it's read off the
  events, as `plan` (the last one's id) and `verdict` (`approve` if any review of it says so; else
  what the last one says, `changes` or `ask`; or null while it has no review) in `--json`. A `changes` or `ask` doesn't take
  an approval back, whether it comes before or after. Only a newer plan does: it isn't approved until a review of it says so. A review of an older plan is kept, and says nothing of the newer one, whenever it comes.
- **Last** is by the order every node has (above): of two plans, or of a `changes` and an `ask`, whose authors hadn't seen each
  other's, depth and then id decide. Which one wins means nothing, but it's the same one everywhere.
- **A target is a repo's name,** `ntwk-tickets`: at most 64 letters, digits, `-`, `_` and `.`, and no `-` first, as `ntwk-agents
  work` takes a name (of any length). It's not a path, a branch or a PR: a plan is read on every machine, and where a repo is differs between them.
- **A review names its plan,** by its id, so it's never taken for one of a newer plan that came meanwhile. It counts
  if the plan is of that ticket, and the review's author had seen it.
- Any member may write either, also a review of their own plan: one runner signs for all its agents, so the rules
  can't tell them apart. They're a record, not a lock. A ticket's status is as it was: `in-progress` while it's planned.

### Nodes from before plans

A node from before keeps plans and reviews and passes them on, but doesn't show them, and counts them once it's
upgraded. Nothing has to be moved, and nodes can be upgraded in any order. Until all are:

- an old and a new one may order two events differently whose authors hadn't seen each other's, such as two
  statuses;
- what reads `show --json` has to do without `plan`, `verdict` and `targets` from an old one.

A home writes what counts by the new rules (`tickets 2`) at its first start, which takes a few seconds once if it holds a lot,
and keeps what the old ones wrote.

## Who signs

You sign as yourself, with `ntwk-me`. What an agent says on a ticket, its runner signs, with its own key,
`ntwk-runner` (the one ntwk-agents' runner writes with), so a ticket can tell your words from an agent's:

```sh
ntwk-tickets comment --as runner t-3f9a2c Done: it was the timer.
ntwk-tickets link --as runner t-3f9a2c https://github.com/colinrozzi/ntwk/pull/12
ntwk-tickets new --as runner --parent t-3f9a2c ntwk "The timer drifts" Seen while fixing this one.
ntwk-tickets status --as runner t-3f9a2c done
```

Plans and reviews too (see Plans).

- The key is `$NTWK_KEYS/ntwk-runner.key`, on the runner's machine, where its agents are. With none there
  it's refused, rather than made.
- The runner's key has to be a member of the project, as anyone's has: if it isn't, nothing is written, and
  the answer is the command that adds it.
- Only the event is signed with it. The node is still yours, and syncs as `ntwk-me`, so a runner needs no
  home or node of its own here, and a keeper needs nothing new.
- A ticket it opens has the runner as its reporter and you as its owner, and `show` says both. You run it if
  you're the project's creator or a manager.
- A status only of a ticket that's assigned to the runner, or that it opened: whoever does the work says when it's
  done. Whose a ticket is stays a person's to set. This keeps
  the record straight, and keeps nothing in: an agent on your machine can reach your key too.

### The coordinator

An agent that runs the others for you (files tickets, hands them out, answers on them) signs with a key of
its own too, `ntwk-coordinator`, so its words aren't taken for yours. Every command takes `--as coordinator`:

```sh
ntwk-tickets project add --all "$(ntwk-tickets me --as coordinator)"    # once: a member of every project
ntwk-tickets new --as coordinator ntwk "The timer drifts" Seen in three places.
ntwk-tickets status --as coordinator t-3f9a2c in-progress
```

- The key is `$NTWK_KEYS/ntwk-coordinator.key`, made the first time anything is run `--as coordinator`. It's
  one per key folder: for the same coordinator on another machine, copy it there.
- `me --as coordinator` prints it. Anywhere else, `me` is you whoever signs: `assign --as coordinator
  t-3f9a2c me` gives you the ticket.
- It has to be a member, as the runner's does: also of a project you start later, so add it there then.
  One that it starts has you as a member too.
- As with the runner's, only events are signed with it: the node is yours, and syncs as `ntwk-me`.
- It's a member like any other, so it runs only the tickets it opened or that are assigned to it, until the
  project's creator makes it a manager: `ntwk-tickets project manager ntwk <its key>`.

## Following

A program that acts on tickets as they change reads them from one command that stays up, instead of asking again and again:

```sh
ntwk-tickets show --follow --json
```

It prints JSON, one value a line:

- **A ticket**, as `show --json` has it but without its `children`, as each of those is told of by itself. First every ticket
  there is, of every project, then one again, whole, whenever something happens to it. It's how the ticket stands and not
  what happened, so a program that starts again needs no place to go on from. It may be told of one that's as it was: after its
  core was started again, it's told of all.
- **`{"in_step": true}`** once it has caught up with the other nodes here, and every ticket has been told. `false`: no other node
  is up, or this one hasn't caught up with them, and no ticket is told of until it has. It's said when it changes, and every
  30 seconds, so silence for much longer means that something's wrong.

It's in step when the other nodes say so, as for a command. It takes no ticket and no `--timeout`. It ends when it's stopped, when it finds that nobody reads it
any more (within half a minute), or, exiting 1, when its store can't be read.

## Done when it's merged

```sh
ntwk-tickets merged                 # every unfinished ticket; or --project ntwk, or t-3f9a2c t-81d0e4
```

asks GitHub, with `gh` (on your PATH, logged in), about the PRs those tickets link. A ticket with one merged,
and none still open, gets a comment that says which PRs were merged and by whom on GitHub, and is made
`done`. Whoever runs the command signs both, so it does this for the tickets they run (the coordinator's, with
`--as coordinator`). There's no `--as runner`: what it goes by is the PRs, and not an agent's word. Run it
after merging, or every so often: nothing here watches GitHub by itself.

- A PR closed without being merged doesn't count, and doesn't hold a ticket up. One still open does, and
  stderr says so.
- Any linked PR counts, whoever linked it and why, so point to one that's only related in a comment.
- A ticket opened again is done by the PRs linked since, not by the ones it had.
- It prints the tickets it finished. If a PR couldn't be asked about, its ticket is left, the others are
  done all the same, and it exits 1.

## Moving from the old format

Before projects were ntwks, a project and each ticket was a state machine of its own, in events a node now
refuses. `migrate` reads an old home (its keeper's store, and its commands') and writes the same as new
events, each signed again by the key that signed it, into this home's `keep`:

```sh
# with the keeper and the commands stopped, on every machine: old and new nodes don't sync
mv ~/.local/share/ntwk-tickets ~/.local/share/ntwk-tickets.old
ntwk-tickets migrate --dry-run ~/.local/share/ntwk-tickets.old     # all but the writing
ntwk-tickets migrate ~/.local/share/ntwk-tickets.old
```

- The old home is only read. Before anything is written, the new rules read all of it in a folder of their
  own, and it stops unless every project, member, ticket, status, assignee, comment and link is as it was.
- Ids are new. A ticket keeps its old one as another name: `show t-<old id>` finds it, and `--json` has it as
  `was`.
- What didn't count by the old rules is left, as it could by the new ones, and listed.
- **An event whose key is on another machine** can't be signed here. A new event's id follows from the old
  one and what that followed, so every machine works out the same ids, also of those. This one writes what
  it can sign and says how many it couldn't, and whose; what follows one of them waits until it comes, and
  a ticket shows without them till then. Its own machine writes it when it migrates, and it comes by syncing.
- **So on several machines:** have each one's old home on all of them (`migrate` takes any number), run it on
  each, and see that they say the same `ids`. If they can't sync, `migrate` takes a home that has been moved
  too, for what was signed there: `ntwk-tickets migrate <old home> <the other's new home>`.

## With agents

`ntwk-agents work --ticket <t-…> <name> <repos>` hands a ticket to an agent (its README says how). The two
apps don't know each other: each runs the other's commands, and each record names the other.

- The agent's start says `for <ticket id>`, for good. Here, whoever hands it over links `agent:<id>`, makes
  the ticket `in-progress` and assigns the runner's key. They sign that, as themselves (or the coordinator
  does, for `ntwk-agents work --as coordinator`): only who runs a ticket may set those two.
- The agent comments, links its branch or PR, and opens tickets for what else it finds, `--as runner`.
- When it judges the work finished, it makes the ticket `done`, `--as runner`. `ntwk-tickets merged` is for the ones
  nobody has finished whose PRs are merged.
- A ticket's agents are a query: `ntwk-agents ls --json`, those whose `for` is its id. So are its parts:
  `ntwk-tickets ls --parent <ticket> --json`, or `children` in `show --json`.

## Building

```sh
./build.sh                                  # target/release/ntwk-tickets: needs nix, nothing else
nix build                                   # the same, in result/bin/
nix develop -c cargo test                   # the tests, after ./build.sh
nix build .#app                             # the app without its host, for a keeper (see The app)
nix develop                                 # the shell build.sh runs in: Rust, lld, ntwk-compose
```

ntwk's and Theater's crates are git dependencies, pinned by the Cargo.locks. The wasms the core is
composed with (ntwk-sync, ntwk-peers, ntwk-causal, ntwk-client and ntwk-accepting), and the node and syncer that ntwk-host and
ntwk-syncer embed, are packages of ntwk's flake, pinned by flake.lock. So ntwk's revision is pinned twice, and has to be the same in
both: `./build.sh` and `nix build` check that it is, and stop if not. To take the newest ntwk and
Theater, in all of them together:

```sh
tools/update-deps.sh
```

Theater is spelled `branch = "main"` everywhere, as in ntwk: to cargo, another `branch` or `rev` is
another Theater, with types that don't match.

### Changing ntwk or Theater with it

With ntwk (and Theater, if you're changing it) checked out beside this repo:

```sh
tools/local-deps.sh on                                      # from ../ntwk, and ../theater if it's there
./build.sh
nix develop $(tools/local-deps.sh args) -c cargo test
tools/local-deps.sh off                                     # back to the pinned ones
```

`on` writes a gitignored `.cargo/config.toml` with cargo's `[patch]`, and build.sh then takes the wasms
from ntwk's flake with `--override-input ntwk git+file:...` (what git tracks in `../ntwk`, committed or
not; `path:` would copy its `target/` too). A new file there needs a `git add`. While it's on, cargo
rewrites the Cargo.locks without the revisions: don't commit them (`off` puts the committed ones
back), and don't `nix build`, which can't see the checkouts. Cargo warns of patches a crate has no
use for; that's fine.

ntwk's flake builds its wasms with the Theater that ntwk's Cargo.locks pin. For ones built with
`../theater`, build them in ntwk and say where they are:

```sh
(cd ../ntwk && tools/local-deps.sh on && ./build.sh)
NTWK_LOCAL_WASMS=$(realpath ../ntwk/build) ./build.sh       # and the same for nix develop
```

## How it's put together

```
app/     tickets-app, the root actor: spawns the node and the core, and restarts them
rules/   tickets-rules, a package: the events, which count, their order, the sync policy
core/    tickets-core's entry: composed with tickets-rules, ntwk-sync, ntwk-peers, ntwk-causal, ntwk-client and ntwk-accepting into
         one actor
src/     the host: runtime.rs (the runtime and the root), lib.rs (App: running it, calling the core),
         names.rs (short names), oneshot.rs (the commands), merged.rs (what `merged` asks of gh),
         migrate.rs (moving old stores), main.rs
tests/   rules.rs, what counts; migrate.rs, moving old stores; core.rs, apps syncing;
         commands.rs, the binary's commands against a keeper; app.rs, the app from its wasms' bytes
```

It's ntwk-chat's layout: a process has one Theater runtime with the root actor in it, which has
everything the app may reach, and spawns the rest with a share of that:

```text
tickets-app                 app/, granted in src/runtime.rs
  ├── ntwk-node             ntwk's node/manifest.toml: its store, <home>/node, and a key of its own
  └── tickets-core          core/manifest.toml: your key and its node's, listening where it syncs
```

The root starts a child again when it ends, and the core with a new node. When it can't, or on the sixth
time, it panics, so that whoever keeps it up can start it afresh.

**Whether another node has a change:** the sync protocol has no word for it, but it can be asked. A peer
told of a range of ids that differs from its own answers with the ids it has there; so the core tells it
that under the event's whole id there's nothing, and a peer that has the event says so.

**Whether this has all that another node has** is asked the same way, under a start of a ntwk's own id: a peer that has the
ntwk lists its genesis. It answers in turn, so after all it had to say before. If nothing came meanwhile that this side sent
something for, there's no more to come; else it's asked again. Each question is under a start of another length,
which the answer names, so a late one isn't taken for the next. And what the node took from a peer counts only once the rules have read it.

### The app

`nix build .#app` has the app without its host, for a keeper to run: `tickets-app.wasm`, the root; the
packages it spawns, `tickets-core.wasm` and `ntwk-node.wasm`, by name; and `ntwk-node.toml`. What a host
of it does is what `ntwk-tickets keep` does, in the same home, so only one of them runs at a time
([examples/keep.toml](examples/keep.toml) is a keeper's entry for it):

- grant it `self`, `rpc`, `message-server`, `random`, `lifecycle`, `runtime` (children, built-in only),
  `filesystem` (its home), `keys` (`ntwk-me`, and `ntwk-node-*` for its node's own) and `tcp`
  (listening where it syncs);
- lock `<home>/lock`, and call `ntwk:tickets/app.setup` with three texts: the home (a full path), the
  address to sync on, and `ntwk-node.toml`'s text;
- list that address in `$NTWK_PEERS/tickets`, and call `ntwk:tickets/peers.add-peer` with each other one
  there, and `ntwk:tickets/peers.tick` every few seconds.

A host needn't have `ntwk-node` and `tickets-core` built in. Whoever spawns the app can find their wasms itself, by their
`pack:` names say, and give them to `ntwk:tickets/app.setup-from`, after `setup`'s three texts: the node's, then the
core's. Its grant of `runtime` is then children, and not built-in only, which would refuse them.
`setup-from-as-runner` and `setup-from-as-coordinator` are to it as `setup-as-...` are to `setup`. A keeper still uses
`setup`, and has the packages by name, until it resolves `pack:` names itself.

## Not yet

- Reaching a node on another machine: the core takes peers' addresses, but nothing asks you for one.
- When things happened: events have an order, not a time.
- A terminal or a page.
- Editing a title or body; taking a ticket from everyone (`assign` to no one).
- Two members who remove each other at the same moment are both out.
- A removed member who writes on, with a node that doesn't refuse it, is heard if any member's node that
  hasn't yet learned of the removal takes it from them.
- Asking a node that shares nothing with this one: once it has said what it syncs, a command takes half a second with nothing
  new for having caught up.
- Reading the whole store before syncing. A core syncs as soon as it's up, while it still reads its store, so it
  asks for much that it has, and sends much that the others have: with a store of thousands of events that's most of a
  command's time. With no other node up, a read answers from what it had read so far, and what only its own home has may be
  missing beside others too. And a node that's just up answers from what it has read: a command that asks it then may say nothing of
  being behind, and lack the rest (t-b55dbbcf3b9c).
