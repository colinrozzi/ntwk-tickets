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

They set its status and assignee. Only the creator names managers. Any member comments, links, plans, reviews plans and
opens tickets.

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

## What others act on is an event the rules check, not words in a comment

Colin, 2027-01-01: "I think part of the hard thing here is that we are building on a shaky foundation. Like we
don't really want to build our actor lifetimes off free text in comments. what do we think about expanding the
tickets state machine to incorporate a plan and plan reviews".

**So:** a plan is an event, with its text and its targets, and a review is one that names its plan and has a verdict
the rules know. Anything else is refused. What's only for people to read stays a comment.

*The words quoted are Colin's. The plan and review events, with a verdict the rules check: ticket t-a4da54ad7e12, as agreed with
Colin, 2027-01-01. The heading's rule, for whatever others act on, and that what's only for people to read stays a comment:
decided in building, there.*

## Approval is read off a ticket, not set

A ticket is approved if any review of its last plan approves it. No status says so, and no one writes it.

**Why:** the plans and reviews say it already. A status beside them could say something else, and someone would have to take it
back when there's a newer plan. This way a newer plan isn't approved, by itself.

**So:** a `changes` or `ask` doesn't take an approval back, whenever it comes; whoever wants something else done writes a
newer plan. The order of two reviews never decides whether a plan is approved.

The rules work it out, and give `plan` and `verdict`, so no reader folds the events itself. Statuses stay `open`,
`in-progress`, `done` and `closed`. Any member may plan and review, as they may comment: a runner signs for all its
agents, so the rules couldn't refuse a review of one's own plan. It's a record, not a lock.

*That it's read, that a newer plan resets it, and no new status: ticket t-a4da54ad7e12, as agreed with Colin, 2027-01-01.
That any approval is enough, and only a newer plan ends it: Colin's decision there, 2027-01-01, as the coordinator passed it on;
the plan had the last review decide. That a target is a repo's name, as a path is one
machine's: decided in building, there, by its plan and that plan's review.*

## Every node writes what the rules accept

The rules are a state machine from a project's ntwk to an accepting one, whose events mirror the graph of the
ones they accept (ntwk's principles, and its accepting/README.md). Every node that runs the rules writes one for
each project, signed with its own key: the keeper's and each command's.

**Why:** the ticket viewer and the ntwk explorer can then read what counts without running the rules. The rules
are pure, so no node knows better than another, and picking one to write for all would need them to agree.

**So:** it isn't synced, as whoever has a project works it out. It holds nothing of its own time, so it's worked
out again at each start, and only what's missing is written: a store from before this needs no migration.
**A change to what counts needs a new version in `RULES`** (rules/src/lib.rs), which makes it a new output. The name it had goes
on the list beside it, `FORMER`: else a node takes its own old output for someone's events, and reads all of it at
each start.

*That the rules accept: decided 2026-12-26 and 2026-12-27 (ticket t-e2fef8f8197b). That every node writes it, and
none syncs it: decided in building, ticket t-adc6a01ef41f.*

## What a node may lack, it says

An answer from a node that's behind looks like any other, and "no ticket" from one is wrong in a way no one can see.

**So:** a command that hasn't caught up still answers, and writes, but says so on stderr, and beside a name it can't
find. It isn't refused: the rules judge an event by what its author had seen, and it's only done once another node has
it. Refusing would let one project that never arrives stop every write. A warning too many is
better than an old answer that looks new. And a core that can't read what its node stored ends, and is started again, rather than go on without it.

*Decided in building, ticket t-5abf6e93b13a, by its plan and that plan's review.*

## A package's name is resolved where the spawner is

Never in a table of the host's. The runtime is given bytes.

**So:** the app takes its children's wasms from whoever spawns it (`ntwk:tickets/app.setup-from`), who found them by
their `pack:` names, and keeps them, as it starts a child again from the same bytes. `setup`, whose children the host
has built in by name, stays only until a keeper resolves `pack:` names itself.

*Colin, 2026-12-28 (ticket t-ba9a91b67b52). That the app keeps the bytes, and doesn't ask for them again: decided in
building, there: what it started with may no longer be there to ask, and a restart shouldn't change what runs.*

## Whoever follows tickets is told how they stand, not what happened

`show --follow` prints each ticket whole, and whole again when it changes. It doesn't print events, and has no cursor.

**Why:** who acts on a ticket decides from all of it. Given events, it would have to ask for the ticket each time, with a command that
may be behind, or work out what the rules already have. And an order to go on from would be this node's own, by arrival. This way
starting and going on are one path, and nothing is lost when either side starts again.

**So:** it says nothing of tickets until it's in step, and then says that.

*State and not events, and telling nothing until it's in step: ticket t-9bc5676c3ea8, by its plan and that plan's review.*

## A node asks whether it's behind, and doesn't guess

A core asks each peer something that it always answers, and in turn. Its answer, if this side asked for nothing more before it came, says that
this has all the peer had read.

**Why:** quiet says nothing. A peer that's busy, or still reading its store, is quiet too, and so is this side while it reads its own. And
what was waited for besides, that each ntwk turns out to be a project, never came for some, so every command warned.

**So:** it doesn't matter what a ntwk is, or whether anyone has it. What this node took counts once the rules have read it. Waiting ends when
nothing has come for a while, or after half a minute, as others may go on writing for good. The protocol gets no new word for it. Quiet still
decides for a peer that shares nothing with this node, as there's nothing to ask it about. And a peer that has read only some of its store
speaks for that: it's only sure once each node reads its store before it syncs.

*Ticket t-b55dbbcf3b9c, by its plan and that plan's review. That each question differs, so a late answer isn't taken for the
next one's, that a node of mine that has yet to take up what it's offered is waited for, and that a peer saying it has dealt with some of
what it was sent counts as something coming (the plan had only events), and the half a minute: decided in building, ticket t-fd6bbce01d7d. With four
commands at once, the keeper was busy with what they sent it for longer than they waited, and all four answered from before.*
