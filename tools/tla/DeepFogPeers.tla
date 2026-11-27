----------------------------- MODULE DeepFogPeers -----------------------------
(***************************************************************************)
(* Sessions working as equals in one deep fog (#88, `deepfog::Peers` and   *)
(* `rpc::fog_peer`), the person and the other ways in and out of it (#156). *)
(*                                                                         *)
(* A connection joins (bringing the fog if there is none), leaves, or goes *)
(* without leaving (closed, crashed). The person brings the fog with       *)
(* `:set deepfog` and clears it with `:set nodeepfog`; an agent does the   *)
(* same with the RPC's `enter` and `clear`. What must hold:                *)
(*                                                                         *)
(*   - only a connection in the fog is a member, and only while it is up;  *)
(*   - the last `leave` clears a fog that a `join` brought, and no other:  *)
(*     one brought otherwise stays for whoever brought it;                 *)
(*   - going without leaving never clears it: nobody would get the diff;   *)
(*   - so a fog a `join` brought stays empty only when a member went       *)
(*     without leaving (the person clears it, or the next to join carries  *)
(*     on with it).                                                        *)
(* Run by tools/tla/check.py.                                              *)
(***************************************************************************)
EXTENDS FiniteSets, TLC

CONSTANTS Conns   \* the connections (model values); one that went does not come back

VARIABLES
    fog,       \* the deep fog is up ('deepfog')
    joined,    \* someone joined this fog (`Peers::members` is `Some`: `[fog N]`, not `[fog]`)
    members,   \* who is in it
    byJoin,    \* a `join` brought it (`Peers::by_join`)
    up,        \* the connections still there
    wentAway,  \* (for the checks) a member of this fog went without leaving
    clearedBy  \* (for the checks) who cleared the fog last

vars == <<fog, joined, members, byJoin, up, wentAway, clearedBy>>

Init ==
    /\ fog = FALSE
    /\ joined = FALSE
    /\ members = {}
    /\ byJoin = FALSE
    /\ up = Conns
    /\ wentAway = FALSE
    /\ clearedBy = "nobody"

\* `fog_clear`: the diff goes to `who`, and the peers are forgotten.
Cleared(who) ==
    /\ fog' = FALSE
    /\ joined' = FALSE
    /\ members' = {}
    /\ byJoin' = FALSE
    /\ clearedBy' = who

\* `fog_enter`: the text is noted, the peers start afresh.
Entered ==
    /\ fog' = TRUE
    /\ joined' = FALSE
    /\ members' = {}
    /\ byJoin' = FALSE
    /\ wentAway' = FALSE

(* `fog` with `join` (`Editor::fog_join`). *)
Join(c) ==
    /\ c \in up
    /\ IF fog
         THEN /\ members' = members \cup {c}
              /\ UNCHANGED <<fog, byJoin, wentAway>>
         ELSE /\ fog' = TRUE
              /\ members' = {c}
              /\ byJoin' = TRUE
              /\ wentAway' = FALSE
    /\ joined' = TRUE
    /\ UNCHANGED <<up, clearedBy>>

(* `fog` with `leave` (`Editor::fog_leave`); refused unless a member. *)
Leave(c) ==
    /\ c \in up
    /\ fog /\ joined /\ c \in members
    /\ IF members = {c} /\ byJoin
         THEN Cleared("leave") /\ UNCHANGED wentAway
         ELSE /\ members' = members \ {c}
              /\ UNCHANGED <<fog, joined, byJoin, wentAway, clearedBy>>
    /\ UNCHANGED up

(* The connection closes without leaving (`Editor::fog_gone`). *)
Gone(c) ==
    /\ c \in up
    /\ up' = up \ {c}
    /\ members' = members \ {c}
    /\ wentAway' = (wentAway \/ c \in members)
    /\ UNCHANGED <<fog, joined, byJoin, clearedBy>>

(* `:set deepfog`, or the RPC's `enter` from a connection. *)
Enter ==
    /\ ~fog
    /\ Entered
    /\ UNCHANGED <<up, clearedBy>>

(* `:set nodeepfog` by the person, or the RPC's `clear` from a connection. *)
PersonClears ==
    /\ fog
    /\ Cleared("person")
    /\ UNCHANGED <<up, wentAway>>

AgentClears(c) ==
    /\ c \in up
    /\ fog
    /\ Cleared("agent")
    /\ UNCHANGED <<up, wentAway>>

Next ==
    \/ \E c \in Conns : Join(c) \/ Leave(c) \/ Gone(c) \/ AgentClears(c)
    \/ Enter \/ PersonClears

Spec == Init /\ [][Next]_vars

Symmetry == Permutations(Conns)

-----------------------------------------------------------------------------
TypeOK ==
    /\ fog \in BOOLEAN /\ joined \in BOOLEAN /\ byJoin \in BOOLEAN
    /\ members \subseteq Conns /\ up \subseteq Conns
    /\ clearedBy \in {"nobody", "leave", "person", "agent"}

(* Only a connection that is up is in the fog, and only while it is up. *)
MembersInFog == members # {} => fog /\ joined
MembersUp == members \subseteq up

(* A fog that a `join` brought and nobody is in any more stays only when a *)
(* member went without leaving.                                            *)
EmptyJoinFog == (fog /\ byJoin /\ members = {}) => wentAway

(* Going without leaving never clears the fog. *)
GoneKeepsFog == [][\A c \in Conns : Gone(c) => fog' = fog]_vars

(* A `leave` clears the fog only when it is the last, in a fog a `join`  *)
(* brought; and a fog brought otherwise is cleared only by someone       *)
(* clearing it.                                                          *)
LeaveClearsJoinFogOnly ==
    [][\A c \in Conns : (Leave(c) /\ ~fog') => (byJoin /\ members = {c})]_vars
=============================================================================
