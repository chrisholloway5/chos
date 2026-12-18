# The firewall

A firewall decides what may pass between this PC and the network, one small packet at a time.

**It protects nothing yet.** chos has no network until Phase 6. The part that decides is built, with the Security program to change its rules and try them, and our own network code asks it about every packet, but only in tests and virtual PCs. No real network is connected to it, and rules are not saved when the PC is switched off. On the desktop, the secret number that protects its table against floods is still a fixed one. It must be random before a real network is connected.

## What it does if you change nothing

- **Coming in:** blocked, unless it is a reply to something this PC asked for.
- **Going out:** the first time a program connects, chos asks you. No answer within a minute means no. The program can't trigger a new question for another five minutes, unless more than 16 programs are asking. You can switch this to "always allow". chos doesn't ask about its own network parts, but a rule can still block them.
- **Damaged, fake or unknown:** blocked. No rule can let it in.
- **When something runs out of room:** blocked, never let through.
- **A new network:** treated as public, like a café, until you say it is private.

A few messages that a network can't work without are always allowed, such as finding the router with IPv6.

## Rules

A rule allows or blocks, for a time or for ever. It can be about one program or all of them, incoming or outgoing, TCP, UDP or ping, certain ports, certain addresses, and public or private networks.

1. **A rule that blocks always beats a rule that allows.**
2. With no rule, the defaults above apply.

A new rule also reaches connections that are already open. Large messages that are only half sent when a rule changes are blocked and have to be sent again.

A rule about an address covers only that address. The same website often has an IPv6 address too, which needs its own rule.

**No program can change its own rules.** Changing any rule needs a special permission. Settings that affect every program can be changed only by the Security program, and that program gets no network itself.

## Compared with Windows and Linux

| | Windows | Linux | chos |
|---|---|---|---|
| Incoming | Blocked | Depends on the version. Ubuntu's firewall is off at first | Blocked |
| Outgoing | Allowed without asking | Allowed without asking | Asks the first time |
| Rules for each program | Yes | Not in the usual tools | Yes |
| Who can change rules | Anything with administrator rights, including installers | Anything with root rights | Only a program given that permission, and never for itself |

It is much smaller than those two. It can't share a connection with other devices, limit speed or look inside encrypted traffic. It does not replace virus scanning.

## Good to know

- **The log** counts everything and keeps the last 128 blocked events in each direction, with the reason in plain words.
- **One program, or a flood from outside, can't use up all the room for connections.** Unanswered requests make way for new ones. Four or more programs working together could still fill it: with open connections for everyone, or with any traffic for visitors from outside. Then new connections fail until some end.
- **It is not made for busy servers.** With about 200 visitors connected to one program, some new ones may be turned away, and about 1,000 is the most. Someone who keeps that many connections open on purpose, or sends a fast flood to that program, can keep its other visitors out. Open connections to two programs at once can keep out visitors of every other program too.
- **Large messages that arrive in pieces** must start with the first piece. Otherwise they are blocked and have to be sent again.

The code is in [`firewall/`](../firewall/src).
