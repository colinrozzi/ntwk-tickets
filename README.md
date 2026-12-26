# ntwk-tickets

Tickets on ntwk: work that people and agents pick up, on every device of yours, with no server.
Each ticket is a state machine of its own, like a chat in ntwk-chat; its changes are signed events
that sync between your nodes and the members of its project.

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
| `project join <project id> <key>` | a project someone added you to, through a member's key |
| `new [--parent <ticket>] <project> <title> [body...]` | open a ticket, perhaps as part of another of the project |
| `ls [--project <p>] [--status <s>] [--assignee <key\|me>] [--parent <ticket>]` | |
| `show <ticket>` | with its parts, and all that happened to it: its comments, links, statuses and assignees |
| `status <ticket> <status>` | `open`, `in-progress`, `done` or `closed` |
| `assign <ticket> <key\|me>` | |
| `comment [--as runner] <ticket> <text...>` | as runner: signed by this machine's runner, for its agent (see Who signs) |
| `link [--as runner] <ticket> <url-or-ref>` | a PR, a branch, an agent, another ticket |
| `keep` | stay up, for the others to sync with |

Each is a node of its own for a moment: it takes a free home (locked, so any number run at once),
catches up with the nodes on this machine, does its one thing, waits until another node has it, and
exits. A change prints the ticket or project as it is after it. Setting what's so already writes nothing.

- `--json` prints the answer as JSON (`show`: the ticket, with its `children` and `changes`), and `--timeout <seconds>`
  is how long to wait, 60 if not said. `--as coordinator` has the agent that coordinates the others sign,
  not you (see Who signs). Options go before a body or a comment, which is taken as it is;
  `--` ends them.
- Exit codes: 0 done; 1 it failed, and stderr says why; 2 asked wrongly; 3 no other node is up that has
  the project (for a new or joined one: that's yours), and nothing was written; 124 timed out, and stderr
  says at what. `projects`, `ls` and `show` answer with no other node up too, from what their home knew
  last, and say so on stderr.

Homes are in `$NTWK_TICKETS_HOME`, or `~/.local/share/ntwk-tickets`: `keep`, and `spare/1`, `spare/2`, ...
It signs with your key from `$NTWK_KEYS` (`~/.local/share/ntwk/keys`), and nodes on this machine find
each other in `$NTWK_PEERS/tickets` (`~/.local/share/ntwk/peers/tickets`).

## The state machines

A **project**:

| event | written by | says |
|---|---|---|
| `project` (the genesis) | anyone | name, members (keys); its author is one too |
| `add`, `remove` | a member | a key |

A **ticket**:

| event | written by | says |
|---|---|---|
| `ticket` (the genesis) | a member of the project | project, title, body; the ticket it's part of, if any (`parent`) |
| `status` | its reporter or its assignee | `open`, `in-progress`, `done` or `closed` |
| `assign` | its reporter or its assignee | who: a member's key (a person's, or a runner's for its agents) |
| `comment` | any member | text |
| `link` | any member | a PR, a branch, an agent, another ticket |

- **Names:** a ticket goes by the shortest start of its id that's its own, at least 6 hex
  characters, as git does with commits (`t-3f9a2c`). No numbering, so no node has to hand them
  out. A project goes by its name, or the start of its id if two share one. Commands take any longer
  start too. What's unique depends on what a node holds: a name that has become too short is refused
  with the ones it could mean.
- **Order:** an event's parents are its machine's heads (what nothing yet follows), and every node
  places events alike, by depth and then id. The last `status` in that order is the ticket's status
  everywhere, the last `assign` its assignee, and the last `add` or `remove` of a key says whether it's a
  member. Events may arrive in any order: each waits for its parents, and all of them for the genesis.
- **Who may** is judged by what the writer had seen (the event's ancestors), not by where it lands among
  concurrent ones. So if you give a ticket to someone else just as its assignee says `done`, both count,
  and no node differs.
- **Members and tickets** are different machines, whose events don't follow each other. So comments,
  links and tickets count if their author was ever a member: what someone said stays when they go. What
  stops them after is that they're refused here, and that no member's node syncs the project with theirs.
  In the same way an `assign` counts if the key it gives the ticket to was ever a member's, and to any
  other it counts on no node, whoever wrote it.
- **Parts:** a ticket says which it's part of when it's opened, and for good. The parent says nothing: its
  parts are the tickets of its project that name it. A parent is another machine, so it isn't judged: one
  that hasn't come, or that's elsewhere, takes nothing from the ticket.
- **Syncing:** a project and all its tickets sync as one scope, so a thousand tickets in step cost one
  exchange; each of a ticket's events names its project for this. A project syncs with its members'
  nodes, who prove their key, and your own nodes sync every project with each other. A removed member's
  node is sent their removal and then disconnected.
- **Joining:** they give you their key (`me`), you add them (`project add`), and they join through yours
  (`project join <project id> <your key>`), while a node of each is up.

The events' bodies are in [rules/rules.pact](rules/rules.pact).

## Who signs

You sign as yourself, with `ntwk-me`. What an agent says on a ticket, its runner signs, with its own key,
`ntwk-runner` (the one ntwk-agents' runner writes with), so a ticket can tell your words from an agent's:

```sh
ntwk-tickets comment --as runner t-3f9a2c Done: it was the timer.
ntwk-tickets link --as runner t-3f9a2c https://github.com/colinrozzi/ntwk/pull/12
```

- The key is `$NTWK_KEYS/ntwk-runner.key`, on the runner's machine, where its agents are. With none there
  it's refused, rather than made.
- The runner's key has to be a member of the project, as anyone's has: if it isn't, nothing is written, and
  the answer is the command that adds it.
- Only the event is signed with it. The node is still yours, and syncs as `ntwk-me`, so a runner needs no
  home or node of its own here, and a keeper needs nothing new.
- Only a comment or a link: a ticket's status and assignee stay a person's to set. This keeps the record
  straight, and keeps nothing in: an agent on your machine can reach your key too.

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
- It's a member like any other, so it may change the status and assignee only of a ticket it opened or that's
  assigned to it. And you may not change those of one it opened, unless it's assigned to you: on a machine
  with its key, `--as coordinator` does it.

## With agents

`ntwk-agents work --ticket <t-…> <name> <repos>` hands a ticket to an agent (its README says how). The two
apps don't know each other: each runs the other's commands, and each record names the other.

- The agent's start says `for <ticket id>`, for good. Here, whoever hands it over links `agent:<id>`, makes
  the ticket `in-progress` and assigns the runner's key. They sign that, as themselves (or the coordinator
  does, for `ntwk-agents work --as coordinator`): only a ticket's
  reporter or its assignee may set those two.
- The agent comments, and links its branch or PR, `--as runner`.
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
composed with (ntwk-sync and ntwk-client), and the node and syncer that ntwk-host and ntwk-syncer embed, are packages
of ntwk's flake, pinned by flake.lock. So ntwk's revision is pinned twice, and has to be the same in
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
rules/   tickets-rules, a package: the events, their order, who may write each, the sync policy
core/    tickets-core's entry: composed with tickets-rules, ntwk-sync and ntwk-client into one actor
src/     the host: runtime.rs (the runtime and the root), lib.rs (App: running it, calling the core),
         names.rs (short names), oneshot.rs (the commands), main.rs
tests/   core.rs, apps syncing; commands.rs, the binary's commands against a keeper
```

It's ntwk-chat's layout: a process has one Theater runtime with the root actor in it, which has
everything the app may reach, and spawns the rest with a share of that:

```text
tickets-app                 app/, granted in src/runtime.rs
  ├── ntwk-node             ntwk's node/manifest.toml: its store, <home>/node
  └── tickets-core          core/manifest.toml: your key, listening where it syncs
```

The root starts a child again when it ends, and the core with a new node. When it can't, or on the sixth
time, it panics, so that whoever keeps it up can start it afresh.

**Whether another node has a change:** the sync protocol has no word for it, but it can be asked. A peer
told of a range of ids that differs from its own answers with the ids it has there; so the core tells it
that under the event's whole id there's nothing, and a peer that has the event says so.

### The app

`nix build .#app` has the app without its host, for a keeper to run: `tickets-app.wasm`, the root; the
packages it spawns, `tickets-core.wasm` and `ntwk-node.wasm`, by name; and `ntwk-node.toml`. What a host
of it does is what `ntwk-tickets keep` does, in the same home, so only one of them runs at a time
([examples/keep.toml](examples/keep.toml) is a keeper's entry for it):

- grant it `self`, `rpc`, `message-server`, `random`, `lifecycle`, `runtime` (children, built-in only),
  `filesystem` (its home), `keys` (`ntwk-me`) and `tcp` (listening where it syncs);
- lock `<home>/lock`, and call `ntwk:tickets/app.setup` with three texts: the home (a full path), the
  address to sync on, and `ntwk-node.toml`'s text;
- list that address in `$NTWK_PEERS/tickets`, and call `ntwk:tickets/peers.add-peer` with each other one
  there, and `ntwk:tickets/peers.tick` every few seconds.

## Not yet

- Reaching a node on another machine: the core takes peers' addresses, but nothing asks you for one.
- When things happened: events have an order, not a time.
- A terminal or a page.
- Editing a title or body; taking a ticket from everyone (`assign` to no one).
- Two members who remove each other at the same moment are both out.
- A removed member who writes on, with a node that doesn't refuse it, is heard if any member's node that
  hasn't yet learned of the removal takes it from them.
- Knowing that a command has caught up: it waits for half a second with nothing new, as ntwk-agents does.
