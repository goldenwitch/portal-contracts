\* SPDX-License-Identifier: BUSL-1.1
------------------------------- MODULE Runner -------------------------------
(***************************************************************************)
(* The behavior layer's runner, as contracts-behaviors/src/running.rs     *)
(* writes it, for one conversation on the side that receives the peer's   *)
(* messages. The protocol layer is abstracted to the journal it records:   *)
(* the peer sends within the credit this side has granted, and the         *)
(* conversation ends as the kind's end, cancelled, or lost. The runner     *)
(* takes the journal's entries, starting behaviors or giving them to the   *)
(* action that awaits the conversation, grants credit, starts the end's    *)
(* and settling's behaviors, keeps the conversation's context, and feeds a *)
(* window.                                                                  *)
(*                                                                         *)
(* What is checked: the outcomes of proposals/behaviors.md that concern    *)
(* order and progress. Sources, and what a behavior does in the world, are *)
(* left out: a source is asked only in this side's sending states, which   *)
(* this conversation, the peer's to send in, does not have.                *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    Credit,     \* the peer's credit window
    Items,      \* the most messages the peer sends, its last among them
    Awaited,    \* the action that opened the conversation awaits its entries
    InOrder,    \* the kind is taken in order
    AppCredit,  \* a behavior returns its message's credit when it finishes
    Settles,    \* a behavior is bound to settling
    Selection,  \* a window on the peer's messages: "none", "newest", or "all"
    ActionAsks  \* the action keeps asking for entries until the end

VARIABLES
    journal,   \* the entries the engine has recorded
    sent,      \* the peer's messages, its last among them
    granted,   \* the credit this side has granted, its window included
    over,      \* the session is over
    settled,   \* the engine has said the conversation settled
    taken,     \* the entries the runner has taken
    beh,       \* for each entry taken, its message's behavior: "none", "running", "done"
    ending,    \* the end's behaviors: "none", "waiting", "running", "done"
    settling,  \* the settled behaviors: "none", "waiting", "running", "done"
    kept,      \* the runner keeps the conversation, and so its context
    wanted,    \* the action has asked for an entry it has not been given
    dropped,   \* the action has let go of the conversation
    chan,      \* what the runner has given the action, not yet received
    got,       \* what the action has received
    win,       \* the entries the window holds
    winRunning,\* the window's run is under way
    winGot,    \* every entry the window's runs have had, in order
    finished,  \* the runner has finished
    due,       \* the conversation is among those the runner's next step goes through
    stepping   \* a step is going through it

vars == <<journal, sent, granted, over, settled, taken, beh, ending, settling, kept,
          wanted, dropped, chan, got, win, winRunning, winGot, finished, due, stepping>>

Msg(n)  == [kind |-> "msg", n |-> n]
Last(n) == [kind |-> "last", n |-> n]
EndOf(k) == [kind |-> k, n |-> 0]
TheEnd == [kind |-> "end", n |-> 0]

Peers(e)     == e.kind \in {"msg", "last"}
LibraryEnd(e) == e.kind \in {"cancelled", "lost"}
IsEnd(e)     == e.kind \in {"last", "cancelled", "lost"}
Ended        == \E i \in 1..Len(journal) : IsEnd(journal[i])
EndIndex     == CHOOSE i \in 1..Len(journal) : IsEnd(journal[i])
EndsWithoutMessage == Len(journal) > 0 /\ LibraryEnd(journal[Len(journal)])
PeerSeq      == SelectSeq(journal, Peers)
PeerTaken    == Len(SelectSeq(SubSeq(journal, 1, taken), Peers))
Running      == {i \in 1..Len(beh) : beh[i] = "running"}
GotEnd       == \E i \in 1..Len(got) : got[i] = TheEnd

Init ==
    /\ journal = <<>> /\ sent = 0 /\ granted = Credit /\ over = FALSE /\ settled = FALSE
    /\ taken = 0 /\ beh = <<>> /\ ending = "none" /\ settling = "none" /\ kept = TRUE
    /\ wanted = FALSE /\ dropped = FALSE /\ chan = <<>> /\ got = <<>>
    /\ win = <<>> /\ winRunning = FALSE /\ winGot = <<>> /\ finished = FALSE
    /\ due = TRUE /\ stepping = FALSE

-----------------------------------------------------------------------------
(* The peer and the engine. *)

PeerSends ==
    /\ ~over /\ ~Ended /\ sent + 1 < Items /\ sent < granted
    /\ journal' = Append(journal, Msg(sent + 1)) /\ sent' = sent + 1
    /\ due' = TRUE
    /\ UNCHANGED <<granted, over, settled, taken, beh, ending, settling, kept, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, stepping>>

PeerFinishes ==
    /\ ~over /\ ~Ended /\ sent < granted
    /\ journal' = Append(journal, Last(sent + 1)) /\ sent' = sent + 1
    /\ due' = TRUE
    /\ UNCHANGED <<granted, over, settled, taken, beh, ending, settling, kept, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, stepping>>

Cancels ==
    /\ ~over /\ ~Ended
    /\ journal' = Append(journal, EndOf("cancelled"))
    /\ due' = TRUE
    /\ UNCHANGED <<sent, granted, over, settled, taken, beh, ending, settling, kept, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, stepping>>

\* The session is lost: a conversation still open ends as lost.
Loses ==
    /\ ~over
    /\ over' = TRUE
    /\ journal' = IF Ended THEN journal ELSE Append(journal, EndOf("lost"))
    /\ due' = TRUE
    /\ UNCHANGED <<sent, granted, settled, taken, beh, ending, settling, kept, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, stepping>>

\* A conversation that ended other than as lost, and whose journal has been taken, settles.
Settles_ ==
    /\ ~over /\ ~settled /\ Ended /\ journal[EndIndex].kind # "lost" /\ taken = Len(journal)
    /\ settled' = TRUE
    /\ due' = TRUE
    /\ UNCHANGED <<journal, sent, granted, over, taken, beh, ending, settling, kept, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, stepping>>

-----------------------------------------------------------------------------
(* The runner. *)

\* running.rs, holds_back.
HoldsBack ==
    IF Awaited
    THEN /\ ~wanted /\ ~dropped /\ Peers(journal[taken + 1])
         /\ ~EndsWithoutMessage /\ ~over
    ELSE /\ InOrder /\ Running # {} /\ ~EndsWithoutMessage /\ ~over

\* running.rs, step: it goes through the conversations that something happened to since the last,
\* and through no other. Whatever happens to this one, or is done for it, so has to make it due.
StepStarts ==
    /\ due /\ ~stepping /\ ~finished
    /\ due' = FALSE /\ stepping' = TRUE
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, settling, kept,
                   wanted, dropped, chan, got, win, winRunning, winGot, finished>>

\* It has done all there was to do for it.
StepEnds ==
    /\ stepping /\ (taken < Len(journal) => HoldsBack)
    /\ ~(settled /\ kept /\ settling = "none") /\ ~(kept /\ over /\ ending # "none")
    /\ stepping' = FALSE
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, settling, kept,
                   wanted, dropped, chan, got, win, winRunning, winGot, finished, due>>

\* running.rs, entry: an entry taken.
Take ==
    /\ stepping /\ taken < Len(journal) /\ ~HoldsBack
    /\ LET e == journal[taken + 1] IN
       /\ taken' = taken + 1
       /\ beh' = Append(beh, IF Peers(e) /\ ~Awaited THEN "running" ELSE "none")
       \* Credit: granted as the entry is taken, unless the kind's behaviors return it.
       /\ granted' = IF Peers(e) /\ (Awaited \/ ~AppCredit) THEN granted + 1 ELSE granted
       /\ chan' = IF ~Awaited \/ dropped THEN chan
                  ELSE chan \o (IF Peers(e) THEN <<e>> ELSE <<>>)
                            \o (IF IsEnd(e) THEN <<TheEnd>> ELSE <<>>)
       /\ wanted' = IF Awaited /\ (Peers(e) \/ IsEnd(e)) THEN FALSE ELSE wanted
       /\ win' = IF Selection = "none" \/ Awaited \/ ~Peers(e) THEN win
                 ELSE IF Selection = "newest" THEN <<e>> ELSE Append(win, e)
       /\ ending' = IF IsEnd(e) /\ ~Awaited THEN "waiting" ELSE ending
       /\ kept' = IF IsEnd(e)
                  THEN ~Awaited /\ Settles /\ e.kind \in {"last", "cancelled"}
                  ELSE kept
    /\ due' = TRUE
    /\ UNCHANGED <<journal, sent, over, settled, settling, dropped, got, winRunning, winGot,
                   finished, stepping>>

\* A message's behavior finishes; one that returns credit returns it.
BehaviorFinishes(i) ==
    /\ beh[i] = "running"
    /\ beh' = [beh EXCEPT ![i] = "done"]
    /\ granted' = IF AppCredit THEN granted + 1 ELSE granted
    /\ due' = (due \/ InOrder \/ AppCredit)
    /\ UNCHANGED <<journal, sent, over, settled, taken, ending, settling, kept, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, stepping>>

\* The end's behaviors start, in a kind taken in order once the behaviors of the message that
\* led to the end have finished.
EndStarts ==
    /\ ending = "waiting"
    /\ InOrder /\ journal[EndIndex].kind = "last" => beh[EndIndex] # "running"
    /\ ending' = "running"
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, settling, kept, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, due, stepping>>

EndFinishes ==
    /\ ending = "running" /\ ending' = "done"
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, settling, kept, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, due, stepping>>

\* running.rs, step: what settled is let go, and its behaviors wait for the end's.
LearnsSettled ==
    /\ stepping /\ settled /\ kept /\ settling = "none"
    /\ kept' = FALSE /\ settling' = "waiting"
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, due, stepping>>

SettledStarts ==
    /\ settling = "waiting" /\ ending = "done" /\ settling' = "running"
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, kept, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, due, stepping>>

SettledFinishes ==
    /\ settling = "running" /\ settling' = "done"
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, kept, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, due, stepping>>

\* running.rs, step: a conversation that will not settle, its session over, is let go.
LetsGo ==
    /\ stepping /\ kept /\ over /\ ending # "none"
    /\ kept' = FALSE
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, settling, wanted,
                   dropped, chan, got, win, winRunning, winGot, finished, due, stepping>>

\* running.rs, run_window: once the previous run finishes, a run with what the window holds.
WindowRuns ==
    /\ ~winRunning /\ win # <<>>
    /\ winRunning' = TRUE /\ winGot' = winGot \o win /\ win' = <<>>
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, settling, kept,
                   wanted, dropped, chan, got, finished, due, stepping>>

WindowRunFinishes ==
    /\ winRunning /\ winRunning' = FALSE
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, settling, kept,
                   wanted, dropped, chan, got, win, winGot, finished, due, stepping>>

\* running.rs, drive: once the session is over and every entry taken.
Finishes ==
    /\ ~finished /\ ~stepping /\ over /\ taken = Len(journal) /\ finished' = TRUE
    /\ kept' = FALSE
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, settling,
                   wanted, dropped, chan, got, win, winRunning, winGot, due, stepping>>

-----------------------------------------------------------------------------
(* The action that awaits the conversation: Awaiting::next and its drop. *)

Asks ==
    /\ Awaited /\ ~dropped /\ ~wanted /\ chan = <<>> /\ ~GotEnd
    /\ wanted' = TRUE
    /\ due' = TRUE
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, settling, kept,
                   dropped, chan, got, win, winRunning, winGot, finished, stepping>>

Receives ==
    /\ Awaited /\ ~dropped /\ chan # <<>>
    /\ got' = Append(got, Head(chan)) /\ chan' = Tail(chan)
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, settling, kept,
                   wanted, dropped, win, winRunning, winGot, finished, due, stepping>>

Drops ==
    /\ Awaited /\ ~dropped
    /\ dropped' = TRUE /\ chan' = <<>>
    /\ due' = TRUE
    /\ UNCHANGED <<journal, sent, granted, over, settled, taken, beh, ending, settling, kept,
                   wanted, got, win, winRunning, winGot, finished, stepping>>

-----------------------------------------------------------------------------

Next ==
    \/ PeerSends \/ PeerFinishes \/ Cancels \/ Loses \/ Settles_
    \/ StepStarts \/ StepEnds \/ Take \/ \E i \in 1..Len(beh) : BehaviorFinishes(i)
    \/ EndStarts \/ EndFinishes \/ LearnsSettled \/ SettledStarts \/ SettledFinishes
    \/ LetsGo \/ WindowRuns \/ WindowRunFinishes \/ Finishes
    \/ Asks \/ Receives \/ Drops

\* The runner, the engine's settling, and behaviors are fair: each step that stays possible is
\* taken. The peer and the session's loss are not: a conversation may wait for the peer for
\* good. The action is fair where it keeps asking.
Fairness ==
    /\ WF_vars(StepStarts) /\ WF_vars(StepEnds) /\ WF_vars(Take) /\ WF_vars(Settles_)
    /\ \A i \in 1..Items + 2 : WF_vars(i \in 1..Len(beh) /\ BehaviorFinishes(i))
    /\ WF_vars(EndStarts) /\ WF_vars(EndFinishes)
    /\ WF_vars(LearnsSettled) /\ WF_vars(SettledStarts) /\ WF_vars(SettledFinishes)
    /\ WF_vars(LetsGo) /\ WF_vars(WindowRuns) /\ WF_vars(WindowRunFinishes)
    /\ WF_vars(Finishes)
    /\ IF ActionAsks THEN WF_vars(Asks) /\ WF_vars(Receives) ELSE TRUE

Spec == Init /\ [][Next]_vars /\ Fairness

-----------------------------------------------------------------------------
(* Safety. *)

\* Credit is granted once for each of the peer's messages taken, or each behavior finished
\* that returns it, and never past them.
CreditOnce ==
    granted <= Credit + PeerTaken

\* The action is given the peer's messages in order, then the end, then nothing.
ActionInOrder ==
    /\ \A i \in 1..Len(got) : got[i] # TheEnd => got[i] = PeerSeq[i]
    /\ \A i \in 1..Len(got) : got[i] = TheEnd => i = Len(got)

\* In a kind taken in order, one message's behaviors run at a time, until the session is over or
\* an end the library records is all that is owed.
OneAtATime ==
    (~Awaited /\ InOrder /\ ~over /\ ~EndsWithoutMessage) => Cardinality(Running) <= 1

\* In a kind taken in order, the end's behaviors start after the message that led there's.
EndAfterItsMessage ==
    (InOrder /\ ending \in {"running", "done"} /\ journal[EndIndex].kind = "last")
        => beh[EndIndex] = "done"

\* Settling's behaviors start after the end's have finished.
SettledAfterEnd ==
    settling \in {"running", "done"} => ending = "done"

\* A window gives no entry twice, and in order: what its runs have had is the peer's messages in
\* order, every one where it selects all, the newest of each span where it selects the newest.
WindowInOrder ==
    Selection = "all" => winGot = SubSeq(PeerSeq, 1, Len(winGot))

\* No two of a window's runs overlap: there is one run at a time by construction, and a run's
\* entries were all taken before it started.
WindowTaken ==
    Len(winGot) + Len(win) <= PeerTaken

Safety ==
    /\ CreditOnce /\ ActionInOrder /\ OneAtATime /\ EndAfterItsMessage /\ SettledAfterEnd
    /\ WindowInOrder /\ WindowTaken

-----------------------------------------------------------------------------
(* Liveness. *)

\* Once the session is over, the runner finishes, whatever the action does.
FinishesOnceOver == over ~> finished

\* Once the session is over, the conversation's context is let go, and no behavior of it runs.
LetGoOnceOver ==
    over ~> (/\ ~kept /\ Running = {} /\ ending # "running" /\ settling # "running")

\* The peer is never held back for good: while the conversation is open, credit comes back.
\* Where the action awaits the conversation, this holds where it keeps asking.
PeerGoesOn ==
    (~Awaited \/ ActionAsks) =>
        [](~Ended /\ ~over /\ sent = granted => <>(granted > sent \/ Ended \/ over))

\* An end is acted on: its behaviors run, or the action receives it.
EndActedOn ==
    Ended ~> (over \/ IF Awaited THEN (dropped \/ ~ActionAsks \/ GotEnd) ELSE ending = "done")

\* A window that selects all gives each of the peer's messages to a run, once its conversation
\* has ended and its journal is taken.
WindowLeavesNoneOut ==
    (Selection = "all" /\ ~Awaited) =>
        ((Ended /\ taken = Len(journal)) ~> (winGot = PeerSeq))

\* A window that selects the newest gives the last of the peer's messages to a run.
WindowGivesTheNewest ==
    (Selection = "newest" /\ ~Awaited) =>
        ((Ended /\ taken = Len(journal) /\ Len(PeerSeq) > 0)
            ~> (Len(winGot) > 0 /\ winGot[Len(winGot)] = PeerSeq[Len(PeerSeq)]))

=============================================================================
