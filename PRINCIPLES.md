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

**Why:** a person and the agent that coordinates for them sign with keys of their own, so with only a ticket's
reporter and assignee running it, neither could run what the other opened. Letting only the creator would fix
that one way. Letting every member would fix it both ways, but runners are members, so agents could close
tickets too. Named managers work both ways, and keep runners out.

**So:** a ticket's `owner` (whose runner opened it) is information, and gives no rights. A manager is judged as
a member is, by what the author had seen, so being removed from the project ends it.

*Decided in building, ticket t-c2a75b6a650d (t-5caabf46380f before it was moved): option E there, the
coordinator's choice of what the agent on it recommended. That what the author had seen is what's judged: ticket
t-e2fef8f8197b, as above.*

## Whoever does a ticket says when it's done

Colin, 2027-01-01: "I think it makes a lot of sense for the implementor of something to be the one to say when
something is done".

**So:** an agent makes the ticket it was given `done`, signed by its runner (`status --as runner`). The rules
needn't change: the ticket is assigned to the runner, and an assignee runs it. A runner still can't finish a
ticket it wasn't given, nor say whose a ticket is.

*Colin, 2027-01-01 (ticket t-7cd244e5249e). That it's `status --as runner`, for any status, and that `assign` stays a
person's: decided in building, there. The command refused it before, though what it writes would have counted.*

## Every node writes what the rules accept

The rules are a state machine from a project's ntwk to an accepting one, whose events mirror the graph of the
ones they accept (ntwk's principles, and its accepting/README.md). Every node that runs the rules writes one for
each project, signed with its own key: the keeper's and each command's.

**Why:** the ticket viewer and the ntwk explorer can then read what counts without running the rules. The rules
are pure, so no node knows better than another, and picking one to write for all would need them to agree.

**So:** it isn't synced, as whoever has a project works it out. It holds nothing of its own time, so it's worked
out again at each start, and only what's missing is written: a store from before this needs no migration.
**A change to what counts needs a new version in `RULES`** (rules/src/lib.rs), which makes it a new output.

*That the rules accept: decided 2026-12-26 and 2026-12-27 (ticket t-e2fef8f8197b). That every node writes it, and
none syncs it: decided in building, ticket t-adc6a01ef41f.*

## A package's name is resolved where the spawner is

Never in a table of the host's. The runtime is given bytes.

**So:** the app takes its children's wasms from whoever spawns it (`ntwk:tickets/app.setup-from`), who found them by
their `pack:` names, and keeps them, as it starts a child again from the same bytes. `setup`, whose children the host
has built in by name, stays only until a keeper resolves `pack:` names itself.

*Colin, 2026-12-28 (ticket t-ba9a91b67b52). That the app keeps the bytes, and doesn't ask for them again: decided in
building, there: what it started with may no longer be there to ask, and a restart shouldn't change what runs.*
