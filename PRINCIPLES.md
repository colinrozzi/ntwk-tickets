# Principles

The decisions that shape ntwk-tickets, with the reason for each where one was given. Judge a change by
these, and by [ntwk's](https://github.com/colinrozzi/ntwk/blob/main/PRINCIPLES.md), which they follow. When a
change makes a new decision of this kind, add it here in the same PR: what, why, what it means in practice,
and where it was decided.

## A project is one ntwk

Its genesis is the ntwk. Members, tickets, statuses, assignees, comments and links are events in it, each
with the project's heads as parents, and each naming its ticket in its body. A ticket's id is its event's.

**So:** a ticket that's part of another says so in its body (`parent-ticket`), not with a parent: a parent
only says what an event's author had seen. Comments stay in tickets for now; moving them to chats is later.

*Decided 2026-12-26 (ticket t-e2fef8f8197b).*

## An event is judged by what its author had seen

It counts if its author was a member, and might write it, as of the events it descends from.

**So:** it's judged once. There's no "was ever a member", and nothing that arrives later makes an event count
that didn't, or the other way round.

*Decided 2026-12-26 (ticket t-e2fef8f8197b).*

## Who runs a ticket: its reporter, its assignee, the project's creator, and managers

They set its status and assignee. Only the creator names managers. Any member comments, links and opens
tickets.

**Why:** a person and the agent that coordinates for them can each run the tickets the other opened, and
runners, which are members too, still can't.

**So:** a ticket's `owner` (whose runner opened it) is information, and gives no rights.

*Decided 2026-12-26 (tickets t-5caabf46380f, option E, and t-e2fef8f8197b).*

## The rules accept, and don't yet write what they accept

The rules are a state machine from a project's ntwk to an accepting one, whose events mirror the graph of the
ones they accept (ntwk's principles). For now each node works that out for itself.

**Why:** a producer is known by its key, and nodes don't have keys of their own yet (ticket t-8dfe04).

*Decided 2026-12-26 and 2026-12-27 (ticket t-e2fef8f8197b).*
