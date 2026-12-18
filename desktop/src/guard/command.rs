//! `firewall` and `ufw` in a terminal. They come through `orders.rs`, as all
//! commands do that the shell cannot answer by itself.
//!
//! Anything that lets more through is only asked for here. The owner must then say yes in the
//! window of Security, so a command that somebody else put in a script cannot open the door.

use chos_services::commands::Reply;
use chos_services::text::Page;
use chos_shell::files::Who;
use chos_shell::text::{Text, find_byte, parse_number, same_word};

use crate::control::Label;
use crate::guard::{
    self, ADD, ALL_PORTS, ASKS, Attempt, Change, Draft, NETWORK, NOTHING, ONLY_PRIVATE,
    ONLY_PUBLIC, OUTGOING, Outcome, POWER, REMOVE, Sentence, YES, address,
};
use crate::orders::{Line, is_admin, reply};
use crate::state::State;
use crate::words;
use crate::words::Words;

/// The words that were typed, one after the other. An empty one comes after the last.
struct Typed<'a> {
    line: &'a Line,
    at: usize,
}

impl<'a> Typed<'a> {
    fn next(&mut self) -> &'a [u8] {
        self.at += 1;
        self.line.get(self.at - 1)
    }
}

/// Does what a command asks for, and writes the answer on the page.
pub fn run(state: &mut State, who: Who, line: &Line) -> Reply {
    let mut words = Typed { line, at: 0 };
    reply(!obey(state, who, &mut words) as u32)
}

fn page(state: &mut State) -> &mut Page {
    &mut state.apps.jobs.page
}

fn tell(state: &mut State, text: Words) {
    page(state).add(text.bytes());
    page(state).push(b'\n');
}

fn is(word: &[u8], wanted: Words) -> bool {
    same_word(word, wanted.bytes())
}

/// Returns false if it did not work.
fn obey(state: &mut State, who: Who, line: &mut Typed) -> bool {
    let ufw = is(line.next(), words!("ufw"));
    let verb = line.next();
    if verb.is_empty() || is(verb, words!("status")) {
        say_status(state);
        return say_rules(state);
    }
    if is(verb, words!("rules")) {
        return say_rules(state);
    }
    if is(verb, words!("log")) {
        return say_log(state);
    }
    if is(verb, words!("on")) || is(verb, words!("enable")) {
        return ask_for(state, who, &Change::new(POWER, 1));
    }
    if is(verb, words!("off")) || is(verb, words!("disable")) {
        return ask_for(state, who, &Change::new(POWER, 0));
    }
    if is(verb, words!("network")) {
        let kind = line.next();
        if is(kind, words!("private")) || is(kind, words!("public")) {
            let private = is(kind, words!("private"));
            return ask_for(state, who, &Change::new(NETWORK, private as u32));
        }
        tell(state, words!("Say public or private."));
        return false;
    }
    if is(verb, words!("default")) {
        return default(state, who, line);
    }
    if is(verb, words!("remove")) || is(verb, words!("delete")) {
        let Some(number) = parse_number(line.next()) else {
            tell(state, words!("Give the number of a rule. firewall rules shows them."));
            return false;
        };
        let number = number.min(u32::MAX as u64) as u32;
        if guard::rule_with(state, number).is_none() {
            tell(state, words!("There is no rule with this number."));
            return false;
        }
        return ask_for(state, who, &Change::new(REMOVE, number));
    }
    let allow = is(verb, words!("allow"));
    if allow || is(verb, words!("block")) || is(verb, words!("deny")) || is(verb, words!("reject"))
    {
        let mut draft = Draft { allow: allow as u32, out: !ufw as u32, ..Draft::PLAIN };
        return details(state, line, &mut draft) && ask_for(state, who, &Change::add(draft));
    }
    let only_ask = is(verb, words!("try"));
    if only_ask || is(verb, words!("practise")) {
        // Practising leaves something behind, in the log and perhaps as a rule.
        if !only_ask && !is_admin(state, who) {
            return refuse(state);
        }
        let mut draft = Draft::PLAIN;
        return details(state, line, &mut draft) && attempt(state, &draft, only_ask);
    }
    tell(state, words!("That is not something the firewall does. Type: help firewall"));
    false
}

/// `default ask` and `default allow`, or the longer way of `ufw`.
fn default(state: &mut State, who: Who, line: &mut Typed) -> bool {
    let (what, way) = (line.next(), line.next());
    let allow = is(what, words!("allow"));
    let no = is(what, words!("ask")) || is(what, words!("deny")) || is(what, words!("block"));
    if is(way, words!("in")) || is(way, words!("incoming")) {
        tell(state, words!("What comes in is always blocked unless a rule allows it."));
        return !allow;
    }
    if !allow && !no {
        tell(state, words!("Say ask or allow."));
        return false;
    }
    ask_for(state, who, &Change::new(OUTGOING, allow as u32))
}

/// Reads the rest of a rule, in any order.
fn details(state: &mut State, line: &mut Typed, draft: &mut Draft) -> bool {
    loop {
        let word = line.next();
        if word.is_empty() {
            break;
        }
        // These only make it easier to read.
        if is(word, words!("to"))
            || is(word, words!("from"))
            || is(word, words!("port"))
            || is(word, words!("proto"))
            || is(word, words!("any"))
            || is(word, words!("anywhere"))
        {
            continue;
        }
        if is(word, words!("out")) || is(word, words!("in")) {
            draft.out = is(word, words!("out")) as u32;
        } else if protocol(word) != 0 {
            draft.protocol = protocol(word);
        } else if is(word, words!("local")) {
            draft.place = 1;
        } else if is(word, words!("on")) {
            let kind = line.next();
            if is(kind, words!("public")) {
                draft.networks = ONLY_PUBLIC;
            } else if is(kind, words!("private")) {
                draft.networks = ONLY_PRIVATE;
            } else {
                tell(state, words!("After on comes public or private."));
                return false;
            }
        } else if is(word, words!("for")) {
            match parse_number(line.next()) {
                Some(minutes) if minutes > 0 && minutes <= 60 * 24 * 365 => {
                    draft.lasts_ms = minutes * 60_000;
                }
                _ => {
                    tell(state, words!("After for comes how many minutes the rule lasts."));
                    return false;
                }
            }
        } else if let Some(ports) = address::parse_ports(word) {
            draft.ports = ports;
        } else if let Some(range) = address::parse_range(word) {
            draft.set_range(range);
        } else if let Some(app) = guard::program_called(word) {
            draft.program = guard::number_of(app);
        } else if is(word, words!("security")) {
            tell(state, guard::trouble(chos_abi::call::Status::NotAllowed));
            return false;
        } else if !with_protocol(word, draft) {
            page(state).add(word);
            tell(state, words!(" is not a program, a port or an address."));
            return false;
        }
    }
    if draft.ports != ALL_PORTS && draft.protocol == 0 {
        draft.protocol = 1;
    }
    if draft.ports != ALL_PORTS && draft.protocol == 3 {
        tell(state, words!("A ping has no port."));
        return false;
    }
    true
}

fn protocol(word: &[u8]) -> u32 {
    if is(word, words!("tcp")) {
        1
    } else if is(word, words!("udp")) {
        2
    } else if is(word, words!("ping")) {
        3
    } else {
        0
    }
}

/// `22/tcp`, as `ufw` writes it.
fn with_protocol(word: &[u8], draft: &mut Draft) -> bool {
    let split = find_byte(word, b'/');
    if split == word.len() {
        return false;
    }
    match (address::parse_ports(&word[..split]), protocol(&word[split + 1..])) {
        (Some(ports), kind) if kind == 1 || kind == 2 => {
            draft.ports = ports;
            draft.protocol = kind;
            true
        }
        _ => false,
    }
}

fn refuse(state: &mut State) -> bool {
    tell(state, words!("You have to be an administrator for this."));
    false
}

/// Makes a change at once if it only blocks more. If not, the owner has to say so.
fn ask_for(state: &mut State, who: Who, change: &Change) -> bool {
    if !is_admin(state, who) {
        return refuse(state);
    }
    if guard::loosens(state, change) {
        // Nobody may put another question under a hand that is about to press Yes.
        if state.guard.asked.what != NOTHING && state.guard.asked != *change {
            tell(
                state,
                words!("Another question is open in the Security window. Answer it first."),
            );
            return false;
        }
        state.guard.asked = *change;
        crate::apps::security::show(state);
        tell(state, words!("This lets more through. Answer the question in the Security window."));
        return true;
    }
    let mut text = Sentence::new();
    guard::say_change(state, change, &mut text);
    match guard::apply(state, change) {
        Ok(()) => {
            page(state).add(b"Done. ");
            page(state).add(text.bytes());
            if change.what == ADD {
                page(state).add(b" (rule ");
                let last = guard::rule_count(state).max(1) - 1;
                if let Some((number, _)) = guard::rule_at(state, last) {
                    page(state).number(number as u64);
                }
                page(state).push(b')');
            }
            page(state).push(b'\n');
            true
        }
        Err(status) => {
            tell(state, guard::trouble(status));
            false
        }
    }
}

/// Asks whether a connection would be allowed, or acts as if it happened.
fn attempt(state: &mut State, draft: &Draft, only_ask: bool) -> bool {
    let one = draft.place == 2 && draft.first == draft.last;
    let port = draft.protocol == 3 || draft.ports[0] == draft.ports[1];
    if draft.program == 0 || !one || !port {
        tell(state, words!("Give a program, one address and one port. Such as:"));
        tell(state, words!("  firewall try files 203.0.113.80 443"));
        return false;
    }
    let attempt = Attempt {
        out: draft.out,
        program: draft.program,
        protocol: draft.protocol,
        port: if draft.protocol == 3 { 0 } else { draft.ports[0] },
        other: draft.first,
    };
    let outcome =
        if only_ask { guard::check(state, &attempt) } else { guard::practise(state, &attempt) };
    let mut text = Label::new();
    say_outcome(&outcome, &mut text);
    page(state).add(text.bytes());
    tell(state, guard::why(outcome.reason));
    if !only_ask && outcome.answer == ASKS {
        crate::apps::security::show(state);
    }
    outcome.answer == YES
}

fn say_outcome(outcome: &Outcome, out: &mut Label) {
    out.add(match outcome.answer {
        YES => b"Allowed. ".as_slice(),
        ASKS => b"You are asked first. ",
        _ => b"Blocked. ",
    });
}

// ---- What there is to see ----

fn say_status(state: &mut State) {
    let [on, private, open] =
        [guard::is_on(state), guard::is_private(state), guard::is_open(state)];
    tell(state, words!("No network card is connected yet, so nothing is protected today."));
    tell(state, if on { words!("Firewall: on") } else { words!("Firewall: off") });
    tell(state, if private { words!("Network: private") } else { words!("Network: public") });
    tell(state, words!("Coming in: blocked, unless a rule allows it"));
    let ask = words!("Going out: you are asked the first time");
    tell(state, if open { words!("Going out: allowed") } else { ask });
}

fn say_rules(state: &mut State) -> bool {
    let mut place = 0;
    while let Some((number, draft)) = guard::rule_at(state, place) {
        if place == 0 {
            tell(state, words!("Rules, where one that blocks always wins:"));
        }
        let mut text = Sentence::new();
        text.number_right(number as u64, 4, b' ');
        text.add(b"  ");
        guard::say_rule(&draft, &mut text);
        page(state).add(text.bytes());
        page(state).push(b'\n');
        place += 1;
    }
    if place == 0 {
        tell(state, words!("There are no rules."));
    }
    true
}

fn say_log(state: &mut State) -> bool {
    let mut way = 0;
    while way < 2 {
        let out = way == 0;
        let names = [words!("Blocked on the way out:"), words!("Blocked on the way in:")];
        tell(state, names[way]);
        let mut back = 0;
        // As many as fit in one answer.
        while back < 40
            && let Some((line, minutes)) = guard::log_line(state, out, back)
        {
            let mut text = Sentence::new();
            text.add(b"  ");
            let mut when = Text::new();
            guard::say_when(state, minutes, &mut when);
            text.add(when.bytes());
            text.add(b"  ");
            guard::say_line(&line, out, &mut text);
            page(state).add(text.bytes());
            page(state).add(b". ");
            tell(state, guard::why(line.reason as u32));
            back += 1;
        }
        if back == 0 {
            tell(state, words!("  Nothing"));
        }
        way += 1;
    }
    true
}
