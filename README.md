# ntwk-tickets

Tickets on ntwk: work that people and agents pick up, on every device of yours, with no server.
Each ticket is a state machine of its own, like a chat in ntwk-chat; its changes are signed events
that sync between your nodes and the members of its project.

Status: a design. The code follows once ntwk-agents and ntwk-chat build from git deps and flakes,
and starts from that layout.

## A ticket

| event | written by | says |
|---|---|---|
| `ticket` (the genesis) | a member of the project | project, title, body |
| `status` | its reporter or its assignee | `open`, `in-progress`, `done` or `closed` |
| `assign` | its reporter or its assignee | who: a key (a person's, or a runner's for its agents) |
| `comment` | any member | text |
| `link` | any member | a PR, a branch, an agent, another ticket |

- **Names:** a ticket goes by a short prefix of its id, as git does with commits (`t-3f9a2c`),
  longer only where two would collide. No numbering, so no node has to hand them out.
- **Order:** concurrent changes are placed the way chat posts are, by depth and then id, so every
  node applies them alike: the last `status` in that order is the ticket's status everywhere.
- **Projects** have members, like a chat: who may open tickets and comment, and whose nodes the
  project's tickets sync with.

## Who signs

You sign as yourself. An agent's runner signs what its agents do, with its runner key (as in
ntwk-agents), so a ticket can tell your changes from an agent's: "pr298, on runner mac".

## With agents

- `ntwk-agents work --ticket <t-…>` starts an agent with the ticket as its brief.
- Its runner writes to the ticket as the agent goes: `in-progress` when it starts, its activity and
  its result as comments, a `link` to its branch or PR.
- So a ticket goes from open, to an agent, to a PR, to done, and every device sees it. A
  coordinator (a person or an agent) can hand out open tickets with the one-shot commands.

## Built like ntwk-chat

```
rules/   tickets-rules, a package: the events, who may write each, the sync policy
core/    the core's entry, composed with tickets-rules, ntwk-sync and ntwk-client
app/     the root actor: node, core (and a page, later)
src/     the host: one-shot commands first (agents are the main users), then a terminal
```
