------------------------------ MODULE KiriEdits ------------------------------
(***************************************************************************)
(* Agents edit one buffer of kiri through the RPC while a person types in  *)
(* it and undoes (#156). Two of the rules the agents work by (CLAUDE.md):  *)
(*                                                                         *)
(*   - an edit is not lost: an agent replaces only what it read, else 409  *)
(*     (`expect`) -- NoBlind, ReplacedSameText;                            *)
(*   - the person can undo: one `u` takes back one author's change, an     *)
(*     agent's edit never folding into the step the person has open in     *)
(*     Insert mode (`Editor::external_edit_in`, found in #51) --           *)
(*     UndoOneAuthor.                                                      *)
(*                                                                         *)
(* (The third, a file is not broken, is the Kani proof of `edits` in       *)
(* src/rpc.rs.) A line has an id besides its text, so that two lines with  *)
(* the same text are told apart: that is what `expect` cannot see.         *)
(* Run by tools/tla/check.py.                                              *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets, TLC

CONSTANTS
    Agents,     \* the agents (model values)
    Texts,      \* what a line can hold
    MaxLen,     \* the most lines in the buffer
    MaxClock,   \* how far the model runs: new line ids and versions come from one clock
    ByVersion,  \* TRUE: an edit carries `if_version`; FALSE: `expect`, as kiri_replace sends
    SplitSteps  \* TRUE: an agent's edit is an undo step of its own; FALSE: as before #51

Person == "person"

VARIABLES
    buf,     \* the buffer: a sequence of [id, t]
    ver,     \* Buffer::version: which text it is (undo brings an old one back)
    clock,   \* where new line ids and versions come from
    snap,    \* what each agent read last: [ok, lines, ver]
    steps,   \* the undo steps: the text before each, and who changed it in the step
    open,    \* the person is in Insert mode: their undo step is open (`undo_snap`)
    before,  \* the text when that step opened
    openBy,  \* who changed the text in the open step
    blind,   \* (for the checks) an agent replaced a line other than the one it read there
    other    \* (for the checks) ... and that line had another text

vars == <<buf, ver, clock, snap, steps, open, before, openBy, blind, other>>

\* Lines [a, b) of s, counted from 0 as the RPC counts them.
Slice(s, a, b) == SubSeq(s, a + 1, b)
Replace(s, a, b, new) == SubSeq(s, 1, a) \o new \o SubSeq(s, b + 1, Len(s))
TextOf(s) == [i \in DOMAIN s |-> s[i].t]

Init ==
    /\ buf \in UNION {{[i \in 1..n |-> [id |-> i, t |-> f[i]]] : f \in [1..n -> Texts]} : n \in 0..2}
    /\ ver = 0
    /\ clock = MaxLen + 1
    /\ snap = [a \in Agents |-> [ok |-> FALSE, lines |-> <<>>, ver |-> 0]]
    /\ steps = <<>>
    /\ open = FALSE
    /\ before = [buf |-> <<>>, ver |-> 0]
    /\ openBy = {}
    /\ blind = FALSE
    /\ other = FALSE

(* An agent reads the buffer (`get_lines`, `get_text`, `kiri_read`). *)
Read(a) ==
    /\ snap' = [snap EXCEPT ![a] = [ok |-> TRUE, lines |-> buf, ver |-> ver]]
    /\ UNCHANGED <<buf, ver, clock, steps, open, before, openBy, blind, other>>

(* An agent replaces lines [s, e) it read with nothing or with one new line *)
(* (`edit`). The positions are those it read; kiri does not move them.      *)
Edit(a) ==
    LET seen == snap[a].lines IN
    /\ snap[a].ok
    /\ \E s \in 0..Len(seen), e \in 0..Len(seen), new \in {<<>>} \cup {<<x>> : x \in Texts} :
        LET put   == IF new = <<>> THEN <<>> ELSE <<[id |-> clock, t |-> new[1]]>>
            after == Replace(buf, s, e, put)
        IN
        /\ s <= e
        /\ s < e \/ put # <<>>
        /\ e <= Len(buf)                                            \* else 400
        /\ IF ByVersion THEN ver = snap[a].ver                      \* else 409
                        ELSE TextOf(Slice(buf, s, e)) = TextOf(Slice(seen, s, e))
        /\ Len(after) <= MaxLen
        /\ buf' = after
        /\ ver' = clock
        /\ blind' = (blind \/ \E i \in 1..(e - s) : buf[s + i].id # seen[s + i].id)
        /\ other' = (other \/ \E i \in 1..(e - s) : buf[s + i].id # seen[s + i].id /\ buf[s + i].t # seen[s + i].t)
        /\ IF SplitSteps
             THEN \* external_edit_in: close the person's step, push the agent's, open theirs again
                  /\ steps' = (IF open /\ openBy # {}
                                 THEN Append(steps, [buf |-> before.buf, ver |-> before.ver, by |-> openBy])
                                 ELSE steps)
                              \o <<[buf |-> buf, ver |-> ver, by |-> {a}]>>
                  /\ before' = IF open THEN [buf |-> after, ver |-> clock] ELSE before
                  /\ openBy' = IF open THEN {} ELSE openBy
             ELSE /\ steps' = IF open THEN steps ELSE Append(steps, [buf |-> buf, ver |-> ver, by |-> {a}])
                  /\ openBy' = IF open THEN openBy \cup {a} ELSE openBy
                  /\ UNCHANGED before
    /\ clock' = clock + 1
    /\ snap' = [snap EXCEPT ![a].ok = FALSE]   \* it reads again before its next edit
    /\ UNCHANGED open

(* The person goes into Insert mode: an undo step opens. *)
Insert ==
    /\ ~open
    /\ open' = TRUE
    /\ before' = [buf |-> buf, ver |-> ver]
    /\ openBy' = {}
    /\ UNCHANGED <<buf, ver, clock, snap, steps, blind, other>>

(* The person types: a new line, or a line written over. *)
Type ==
    /\ open
    /\ \E i \in 0..Len(buf), j \in {0, 1}, x \in Texts :
        /\ i + j <= Len(buf)
        /\ Len(buf) - j < MaxLen
        /\ buf' = Replace(buf, i, i + j, <<[id |-> clock, t |-> x]>>)
    /\ ver' = clock
    /\ clock' = clock + 1
    /\ openBy' = openBy \cup {Person}
    /\ UNCHANGED <<snap, steps, open, before, blind, other>>

(* <Esc>: the step closes, if anything changed in it. *)
Esc ==
    /\ open
    /\ open' = FALSE
    /\ steps' = IF openBy # {} THEN Append(steps, [buf |-> before.buf, ver |-> before.ver, by |-> openBy]) ELSE steps
    /\ openBy' = {}
    /\ UNCHANGED <<buf, ver, clock, snap, before, blind, other>>

(* `u`: the last step goes back, whoever made it. *)
Undo ==
    /\ ~open
    /\ steps # <<>>
    /\ buf' = steps[Len(steps)].buf
    /\ ver' = steps[Len(steps)].ver
    /\ steps' = SubSeq(steps, 1, Len(steps) - 1)
    /\ UNCHANGED <<clock, snap, open, before, openBy, blind, other>>

Next ==
    \/ \E a \in Agents : Read(a) \/ Edit(a)
    \/ Insert \/ Type \/ Esc \/ Undo

Spec == Init /\ [][Next]_vars

Limit == clock <= MaxClock
Symmetry == Permutations(Agents)

-----------------------------------------------------------------------------
Line == [id : Nat, t : Texts]

TypeOK ==
    /\ buf \in Seq(Line) /\ Len(buf) <= MaxLen
    /\ \A a \in Agents : snap[a].lines \in Seq(Line)
    /\ \A i \in DOMAIN steps : steps[i].by \subseteq Agents \cup {Person}
    /\ open \in BOOLEAN /\ blind \in BOOLEAN /\ other \in BOOLEAN

(* One `u` takes back the change of one author. *)
UndoOneAuthor ==
    /\ \A i \in DOMAIN steps : Cardinality(steps[i].by) = 1
    /\ Cardinality(openBy) <= 1

(* No agent replaces a line other than the one it read there. Holds with   *)
(* `if_version`. With `expect` it does not: a line with the same text put  *)
(* above meanwhile (by the person, or another agent) is replaced instead,  *)
(* and the one the agent read stays (KiriEditsBlind.cfg shows how).        *)
NoBlind == ~blind

(* What `expect` does promise: a line replaced in place of the one read    *)
(* has the text the agent read there.                                      *)
ReplacedSameText == ~other
=============================================================================
