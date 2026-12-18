//! Security: the firewall's window, its question, and the same things in the Terminal.

mod common;

use chos_desktop::apps::App;
use chos_desktop::control::Widget;
use chos_desktop::event::key;
use chos_desktop::guard::{self, Change, Draft, number_of};
use chos_desktop::state::WINDOWS;
use chos_desktop::storm::Storm;
use common::{Desk, centre};

/// What the window says at the top, whatever else is true.
const WARNING: &str = "No network card is connected yet, so nothing is protected today.";

fn security() -> (Desk, u32) {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Security);
    (d, slot)
}

/// Types a command in the Terminal and returns what came out.
fn run(d: &mut Desk, command: &str) -> String {
    let there = (0..WINDOWS as u32).find(|&w| d.shows(w) && d.window(w).app == App::Terminal);
    match there {
        Some(slot) => d.focus(slot),
        None => drop(d.open_app(App::Terminal)),
    }
    d.enter("clear");
    d.enter(&format!("{command} > out.txt"));
    String::from_utf8(d.file("/home/me/out.txt").unwrap()).unwrap()
}

fn rules(d: &Desk) -> Vec<Draft> {
    (0..guard::rule_count(d)).map(|place| guard::rule_at(d, place).unwrap().1).collect()
}

/// Every page says that nothing is protected, also when the firewall is on.
#[test]
fn it_never_looks_safe() {
    let (mut d, _) = security();
    for page in ["Overview", "Rules", "Log", "Try it"] {
        d.press(page);
        assert!(d.sees(WARNING), "{page}");
    }
    assert!(run(&mut d, "firewall").starts_with(WARNING));
    d.open_app(App::Security);
    d.press("Overview");
    d.click(d.look_for(Widget::Switch));
    assert!(!guard::is_on(&d));
    assert!(d.sees(WARNING) && d.sees("The firewall is also switched off"));
    assert!(d.sees("Nothing would be checked."));
    d.press("Try it");
    d.press("Check");
    assert!(d.sees("This would be allowed") && d.sees("The firewall is switched off."));
    d.press("Overview");
    d.click(d.look_for(Widget::Switch));
    assert!(guard::is_on(&d));
}

#[test]
fn the_network_and_the_normal_answer_can_be_chosen() {
    let (mut d, _) = security();
    assert!(!guard::is_private(&d) && !guard::is_open(&d));
    d.press("Public");
    d.press("Private");
    assert!(guard::is_private(&d) && d.sees("Like at home."));
    d.press("Ask the first time");
    d.press("Let them all");
    assert!(guard::is_open(&d));
    d.press("Try it");
    d.press("Check");
    assert!(d.sees("This would be allowed"));
}

#[test]
fn a_rule_is_made_changed_and_removed() {
    let (mut d, slot) = security();
    d.press("Rules");
    assert!(d.sees("There are no rules"));
    d.press("New rule");
    d.press("Allow");
    d.press("Every program");
    d.press("Files");
    d.press("Any kind");
    d.press("TCP");
    d.press("All");
    d.type_text("80-90");
    d.press("Anywhere");
    d.press("Certain addresses");
    d.press("Such as 203.0.113.0/24");
    d.type_text("203.0.113.0/24");
    d.press("Public and private");
    d.press("Private ones only");
    d.press("For ever");
    d.press("1 hour");
    d.press("Save");
    let [rule] = rules(&d)[..] else { panic!("{}", guard::rule_count(&d)) };
    assert_eq!((rule.allow, rule.out, rule.program), (1, 1, number_of(App::Files)));
    assert_eq!((rule.protocol, rule.ports), (1, [80, 90]));
    assert_eq!((rule.place, rule.networks), (2, guard::ONLY_PRIVATE));
    assert!(rule.lasts_ms <= 3_600_000 && rule.lasts_ms > 3_500_000);
    let whole =
        "Files may connect to 203.0.113.0/24, TCP ports 80-90, on private networks, for 60 minutes";
    assert!(d.sees("203.0.113.0/24, TCP ports 80-90"), "{}", common::script::read_out(d.list()));

    // Changing it keeps everything that was not touched, also the time.
    d.wait(10 * 60_000);
    d.press("Edit");
    assert!(d.sees("80-90") && d.sees("203.0.113.0/24") && d.sees("As long as it did"));
    d.press("Block");
    d.press("Save");
    let [changed] = rules(&d)[..] else { panic!() };
    assert!(changed.lasts_ms < 51 * 60_000 && changed.lasts_ms > 49 * 60_000);
    assert_eq!(Draft { allow: 1, lasts_ms: rule.lasts_ms, ..changed }, rule, "{whole}");

    // Delete works on the list, and nothing is left to select.
    d.window_mut(slot).focus = 0;
    d.press("Delete");
    assert_eq!(guard::rule_count(&d), 0);
    d.press("Delete");
    d.press("Edit");
    assert!(d.sees("There are no rules"));
}

#[test]
fn a_rule_ends_when_its_time_is_over() {
    let mut d = Desk::new(1600, 900);
    let mut draft = Draft { lasts_ms: 60_000, ..Draft::PLAIN };
    guard::apply(&mut d, &Change::add(draft)).unwrap();
    draft.lasts_ms = 0;
    draft.protocol = 2;
    guard::apply(&mut d, &Change::add(draft)).unwrap();
    d.wait(59_000);
    assert_eq!(guard::rule_count(&d), 2);
    d.wait(2_000);
    assert_eq!(rules(&d), [draft]);
}

#[test]
fn nonsense_in_the_form_is_refused_and_explained() {
    let (mut d, _) = security();
    d.press("Rules");
    d.press("New rule");
    d.press("Any kind");
    d.press("UDP");
    d.press("All");
    for wrong in ["70000", "90-80", "x"] {
        d.with(key::CTRL, b'A' as u32);
        d.type_text(wrong);
        d.press("Save");
        assert!(d.sees("Ports are numbers from 1 to 65535"), "{wrong}");
        assert_eq!(guard::rule_count(&d), 0);
        d.press(wrong);
    }
    d.with(key::CTRL, b'A' as u32);
    d.key(key::BACKSPACE);
    d.press("Anywhere");
    d.press("Certain addresses");
    d.press("Such as 203.0.113.0/24");
    for wrong in ["", "1.2.3", "300.1.1.1", "10.0.0.0/33", "10.0.0.9-10.0.0.1"] {
        d.with(key::CTRL, b'A' as u32);
        d.key(key::BACKSPACE);
        d.type_text(wrong);
        // Enter saves as well.
        d.key(key::ENTER);
        assert!(d.sees("That is not an address"), "{wrong}");
        assert_eq!(guard::rule_count(&d), 0);
    }
    d.type_text("\u{8}");
    d.key(key::ESCAPE);
    d.key(key::ESCAPE);
    assert!(d.sees("New rule"));
}

/// Looking does not leave anything behind, but practising does.
#[test]
fn check_changes_nothing_and_practise_asks() {
    let (mut d, _) = security();
    d.press("Try it");
    let before = guard::digest(&d);
    for _ in 0..3 {
        d.press("Check");
        assert!(d.sees("You would be asked first"));
    }
    assert_eq!(guard::digest(&d), before);
    assert!(guard::question(&d, 0).is_none());
    d.press("Practise");
    assert!(d.sees("Terminal wants to connect") && d.sees("To 203.0.113.80, TCP port 443"));
    assert!(d.sees("This is only practice"));
    // Enter is the first button, and that one says no.
    d.key(key::ENTER);
    let [rule] = rules(&d)[..] else { panic!() };
    assert_eq!((rule.allow, rule.program), (0, number_of(App::Terminal)));
    d.press("Practise");
    assert!(d.sees("Blocked") && d.sees("A rule"));
    d.press("Log");
    assert!(d.sees("Terminal to 203.0.113.80, TCP port 443"));
    d.press("Coming in");
    assert!(d.sees("Nothing was blocked"));
}

#[test]
fn allowing_for_an_hour_lasts_an_hour() {
    let (mut d, _) = security();
    d.press("Try it");
    d.press("Practise");
    d.press("Allow 1 hour");
    d.press("Practise");
    assert!(d.sees("Allowed"));
    d.wait(3_600_000);
    assert_eq!(guard::rule_count(&d), 0);
    d.press("Check");
    assert!(d.sees("You would be asked first"));
    d.press("Practise");
    d.press("Allow");
    assert_eq!(rules(&d)[0].lasts_ms, 0);
}

#[test]
fn no_answer_means_no() {
    let (mut d, slot) = security();
    d.press("Try it");
    d.press("Practise");
    assert!(d.sees("59 seconds left") || d.sees("60 seconds left"));
    d.wait(5_000);
    assert!(d.sees("54 seconds left") || d.sees("55 seconds left"));
    for _ in 0..60 {
        d.wait(1_000);
    }
    assert!(!d.sees("wants to connect"), "it closes by itself");
    assert_eq!(guard::rule_count(&d), 0);
    // For a while the firewall blocks it without asking again.
    d.press("Practise");
    assert!(!d.sees("wants to connect") && d.sees("Blocked"));
    d.wait(6 * 60_000);
    d.press("Practise");
    assert!(d.sees("wants to connect"));
    // Escape puts it off, and closing the window does not wait for an answer.
    d.key(key::ESCAPE);
    assert!(!d.sees("wants to connect") && guard::question(&d, 0).is_some());
    d.title_click(slot, 0);
    assert!(!d.shows(slot));
}

#[test]
fn the_terminal_tightens_at_once_but_has_to_ask_to_loosen() {
    let mut d = Desk::new(1600, 900);
    let told = run(&mut d, "firewall block files");
    assert_eq!(told, "Done. Files may not connect anywhere (rule 1)\n");
    assert_eq!(rules(&d)[0].program, number_of(App::Files));
    for (command, words) in [
        ("firewall allow files", "Files may connect anywhere"),
        ("firewall off", "Switch the firewall off"),
        ("firewall network private", "Treat this network as private"),
        ("firewall default allow", "Let every program connect"),
        ("firewall remove 1", "Remove: Files may not connect anywhere"),
        ("ufw disable", "Switch the firewall off"),
        ("ufw allow 22/tcp", "Anyone may connect to this PC, TCP port 22"),
    ] {
        let before = guard::digest(&d);
        let told = run(&mut d, command);
        assert!(told.contains("Answer the question in the Security window"), "{command}: {told}");
        assert!(d.sees("Terminal wants to let more through") && d.sees(words), "{command}");
        assert_eq!(guard::digest(&d), before, "{command} has not happened yet");
        // Enter, typed a moment too late in the Terminal, says no.
        d.key(key::ENTER);
        assert!(!d.sees("Terminal wants to let more through"));
        assert_eq!(guard::digest(&d), before, "{command} was refused");
    }
    run(&mut d, "ufw allow 22/tcp");
    d.press("Yes");
    assert_eq!(rules(&d)[1].ports, [22, 22]);
    run(&mut d, "firewall network private");
    d.press("Yes");
    assert!(guard::is_private(&d));
    assert!(run(&mut d, "firewall network public").starts_with("Done."));
    assert!(!guard::is_private(&d));
    // A window that is closed instead of answered means no as well.
    run(&mut d, "firewall off");
    d.title_click(d.active, 0);
    assert!(guard::is_on(&d));
    d.open_app(App::Security);
    assert!(!d.sees("Terminal wants"));
}

#[test]
fn what_the_terminal_shows() {
    let mut d = Desk::new(1600, 900);
    let status = run(&mut d, "firewall");
    assert!(status.contains("Firewall: on\nNetwork: public\n") && status.ends_with("no rules.\n"));
    run(&mut d, "firewall block in udp 100-200 on public for 90");
    run(&mut d, "ufw deny from 198.51.100.7");
    let told = run(&mut d, "firewall rules");
    assert!(told.contains("   1  Nobody may connect to this PC, UDP ports 100-200, on public networks, for 90 minutes\n"), "{told}");
    assert!(told.contains("   2  198.51.100.7 may not connect to this PC\n"), "{told}");
    assert!(run(&mut d, "firewall remove 1").contains("more through"));
    d.press("No");
    assert!(run(&mut d, "firewall try files 203.0.113.80 443").starts_with("You are asked first."));
    assert!(run(&mut d, "firewall try files in 198.51.100.7 22").starts_with("Blocked. "));
    assert!(run(&mut d, "firewall log").contains("way out:\n  Nothing\n"));
    run(&mut d, "firewall block files");
    assert!(run(&mut d, "firewall practise files 203.0.113.80 443").starts_with("Blocked. "));
    let log = run(&mut d, "firewall log");
    assert!(log.contains("06:10  Files to 203.0.113.80, TCP port 443. "), "{log}");
    for (wrong, words) in [
        ("firewall dance", "help firewall"),
        ("firewall allow nobody", "nobody is not a program, a port or an address."),
        ("firewall block ping 80", "A ping has no port."),
        ("firewall block files for ever", "how many minutes"),
        ("firewall remove 99", "no rule with this number"),
        ("firewall remove me", "Give the number"),
        ("firewall try files", "one address and one port"),
        ("firewall block security", "cannot have rules about itself"),
        ("firewall network mine", "Say public or private."),
    ] {
        assert!(run(&mut d, wrong).contains(words), "{wrong}");
        d.enter(&format!("{wrong} > /dev/null || echo failed > code.txt"));
        assert_eq!(d.file("/home/me/code.txt").unwrap(), b"failed\n", "{wrong}");
    }
}

/// There is room for 128 rules. The last 32 places are only for blocking.
#[test]
fn a_full_list_says_so() {
    let mut d = Desk::new(1600, 900);
    for i in 0..96 {
        let draft = Draft { allow: 1, protocol: 1, ports: [i + 1, i + 1], ..Draft::PLAIN };
        guard::apply(&mut d, &Change::add(draft)).unwrap();
    }
    d.open_app(App::Security);
    d.press("Rules");
    d.press("New rule");
    d.press("Allow");
    d.press("Save");
    assert!(d.sees("There is no room for another rule"));
    d.press("Block");
    d.press("Save");
    assert_eq!(guard::rule_count(&d), 97);
    // Saving shows the new one, at the end of the list.
    assert!(d.sees("No program may connect anywhere"));
    d.key(key::HOME);
    assert!(d.sees("TCP port 1"));
    // The firewall for trying has the same rules.
    d.press("Try it");
    d.press("Check");
    assert!(d.sees("This would be blocked"));
}

/// A whole rule, its check and its end without the mouse, in the smallest window.
#[test]
fn it_works_by_keyboard_alone_at_any_size() {
    for scale in 0..3 {
        let mut d = Desk::new(1600, 900);
        d.set_scale(scale);
        let slot = d.open_app(App::Security);
        let least = App::Security.smallest().map(|n| d.scale().px(n));
        let area = d.area(slot);
        d.drag((area.right() - 2, area.bottom() - 2), (area.x + 1, area.y + 1));
        assert_eq!([d.area(slot).w, d.area(slot).h], least);
        d.go((5, 700));
        // The list is what the keys go to when nothing else has them.
        const LIST: u32 = 0;
        let name = |d: &Desk| d.window(slot).focus;
        let until = |d: &mut Desk, id: u32| {
            for _ in 0..40 {
                if name(d) == id {
                    return;
                }
                d.key(key::TAB);
                let part = chos_desktop::apps::focused(d, slot);
                if part.widget == Widget::Desktop {
                    continue; // After the last part comes the whole window.
                }
                let body = d.body(slot);
                assert!(part.area.y >= body.y && part.area.bottom() <= body.bottom(), "{part:?}");
            }
            panic!("Tab never comes to part {id}");
        };
        until(&mut d, 1);
        d.key(key::RIGHT);
        until(&mut d, 20);
        d.key(key::ENTER);
        assert!(d.sees("What it does"));
        // Every part of the form, down to the last one.
        until(&mut d, 42);
        until(&mut d, 43);
        d.key(key::ENTER);
        assert_eq!(guard::rule_count(&d), 1, "{scale}");
        until(&mut d, LIST);
        d.key(key::ENTER);
        assert!(d.sees("What it does"), "Enter changes the rule that was just made");
        // The first Escape leaves the part that has the keys, the second one the form.
        d.key(key::ESCAPE);
        d.key(key::ESCAPE);
        assert!(!d.sees("What it does"));
        until(&mut d, LIST);
        d.key(key::DELETE);
        assert_eq!(guard::rule_count(&d), 0);
        until(&mut d, 2);
        d.key(key::RIGHT);
        d.key(key::RIGHT);
        until(&mut d, 68);
        d.key(key::ENTER);
        assert!(d.sees("Terminal wants to connect"));
        for words in ["Block", "Allow 1 hour", "Allow"] {
            let place = common::script::find(d.look_at(), words).unwrap();
            let body = d.body(slot);
            assert!(body.contains(place.0, place.1), "{words} at {scale}");
        }
        d.key(key::RIGHT);
        d.key(key::RIGHT);
        d.key(key::ENTER);
        assert_eq!(rules(&d)[0].allow, 1);
    }
}

/// Two firewalls that were treated alike are alike, and no setting is left out of the sum.
#[test]
fn the_sum_stands_for_the_whole_firewall() {
    let start = |change: Option<Change>| {
        let mut d = Desk::new(1600, 900);
        if let Some(change) = change {
            guard::apply(&mut d, &change).unwrap();
        }
        guard::digest(&d)
    };
    let nothing = start(None);
    let plain = Draft::PLAIN;
    let mut range = plain;
    range.set_range([chos_desktop::guard::address::parse(b"203.0.113.5").unwrap(); 2]);
    let all = [
        Change::new(guard::NETWORK, 1),
        Change::new(guard::OUTGOING, 1),
        Change::add(plain),
        Change::add(Draft { allow: 1, ..plain }),
        Change::add(Draft { out: 0, ..plain }),
        Change::add(Draft { program: number_of(App::Files), ..plain }),
        Change::add(Draft { protocol: 1, ..plain }),
        Change::add(Draft { protocol: 1, ports: [1, 2], ..plain }),
        Change::add(Draft { place: 1, ..plain }),
        Change::add(range),
        Change::add(Draft { networks: 1, ..plain }),
        Change::add(Draft { lasts_ms: 60_000, ..plain }),
    ];
    let mut sums: Vec<u64> = all.iter().map(|change| start(Some(*change))).collect();
    assert_eq!(sums[0], start(Some(all[0])));
    sums.push(nothing);
    sums.sort();
    sums.dedup();
    assert_eq!(sums.len(), all.len() + 1);
    let (mut d, _) = security();
    let body = d.body(d.active);
    d.click(centre(body));
    assert_eq!(guard::digest(&d), nothing);
}

/// Makes somebody else the administrator, so that we are an ordinary account.
fn step_down(d: &mut Desk) {
    for command in ["useradd anna", "gpasswd -a anna admins", "gpasswd -d me admins"] {
        run(d, command);
    }
    assert!(!guard::may_change(d));
}

/// The window is no way around what the Terminal refuses.
#[test]
fn only_administrators_change_anything_in_the_window() {
    const ONLY: &str = "Only an administrator can change the firewall.";
    let mut d = Desk::new(1600, 900);
    let files = Draft { program: number_of(App::Files), ..Draft::PLAIN };
    guard::apply(&mut d, &Change::add(files)).unwrap();
    step_down(&mut d);
    let before = guard::digest(&d);
    let refused = |d: &mut Desk, what: &str| {
        assert!(d.sees(ONLY), "{what}: {}", common::script::read_out(d.list()));
        assert_eq!(guard::digest(d), before, "{what}");
        assert!(guard::is_on(d), "{what}");
        d.notice.clear();
    };
    d.open_app(App::Security);
    d.click(d.look_for(Widget::Switch));
    refused(&mut d, "the switch");
    d.press("Public");
    d.press("Private");
    refused(&mut d, "the network");
    d.press("Ask the first time");
    d.press("Let them all");
    refused(&mut d, "what goes out");
    d.press("Rules");
    d.press("Files may not connect anywhere");
    d.press("Delete");
    refused(&mut d, "the button");
    d.key(key::DELETE);
    refused(&mut d, "the key");
    for button in ["Edit", "New rule"] {
        d.press(button);
        d.press("Allow");
        d.press("Save");
        refused(&mut d, button);
        d.press("Cancel");
    }
    d.press("Try it");
    d.press("Practise");
    assert!(d.sees("Only an administrator can practise."));
    assert!(run(&mut d, "firewall practise paint 203.0.113.80 443").contains("administrator"));
    assert_eq!(guard::digest(&d), before);
    // Looking is for everyone.
    d.open_app(App::Security);
    d.press("Check");
    assert!(d.sees("You would be asked first"));
}

/// A question that is still open does not count any more once its owner is no administrator.
#[test]
fn an_old_question_gives_nobody_more_rights() {
    for (command, yes) in
        [("firewall off", "Yes"), ("firewall practise files 203.0.113.80 443", "Allow")]
    {
        let mut d = Desk::new(1600, 900);
        run(&mut d, command);
        step_down(&mut d);
        d.open_app(App::Security);
        d.press(yes);
        assert!(guard::is_on(&d) && d.sees("Only an administrator"), "{command}");
        assert_eq!(guard::rule_count(&d), 0, "{command}");
        assert!(!d.sees("wants to"), "{command}: the window can be used again");
    }
}

/// What is asked stays the same from the moment somebody can read it until there is an answer.
#[test]
fn a_question_is_never_swapped_for_another_one() {
    let mut d = Desk::new(1600, 900);
    run(&mut d, "firewall network private");
    d.key(key::RIGHT); // Yes is ready to be pressed.
    let told = run(&mut d, "firewall off");
    assert!(told.contains("Another question is open"), "{told}");
    assert!(run(&mut d, "firewall network private").contains("Answer the question"));
    assert!(run(&mut d, "firewall practise files 203.0.113.80 443").contains("asked first"));
    d.open_app(App::Security);
    assert!(d.sees("Treat this network as private"));
    d.press("Yes");
    assert!(guard::is_private(&d) && guard::is_on(&d));

    // The program is next. What the Terminal wants now has to wait for that.
    assert!(d.sees("Files wants to connect"));
    run(&mut d, "firewall off");
    d.open_app(App::Security);
    assert!(d.sees("Files wants to connect"));
    d.press("Allow 1 hour");
    assert!(guard::is_on(&d) && guard::rule_count(&d) == 1);
    assert!(d.sees("Switch the firewall off"));
    d.press("No");
    assert!(guard::is_on(&d) && !d.sees("wants to"));
}

#[test]
fn a_question_that_was_put_off_does_not_hide_the_next_one() {
    let mut d = Desk::new(1600, 900);
    for program in ["Files", "Paint", "Clock"] {
        let told = run(&mut d, &format!("firewall practise {program} 203.0.113.80 443"));
        assert!(told.starts_with("You are asked first."), "{told}");
        d.open_app(App::Security);
        assert!(d.sees(&format!("{program} wants to connect")), "{program}");
        d.key(key::ESCAPE);
        assert!(!d.sees("wants to connect"), "{program}");
    }
    assert_eq!(guard::rule_count(&d), 0);
}

/// Some rules only count on public networks, so going there can open a door as well.
#[test]
fn going_to_a_public_network_asks_if_that_lets_more_through() {
    for (rule, asks) in [
        ("ufw allow 22/tcp on public", true),
        ("firewall block in tcp 22 on private", true),
        ("ufw allow 22/tcp on private", false),
        ("firewall block in tcp 22 on public", false),
        ("firewall block in tcp 22", false),
    ] {
        let mut d = Desk::new(1600, 900);
        run(&mut d, rule);
        if d.sees("Terminal wants") {
            d.press("Yes");
        }
        assert_eq!(guard::rule_count(&d), 1);
        guard::apply(&mut d, &Change::new(guard::NETWORK, 1)).unwrap();
        let told = run(&mut d, "firewall network public");
        assert_eq!(told.contains("Answer the question"), asks, "{rule}: {told}");
        assert_eq!(guard::is_private(&d), asks, "{rule}");
    }
}

/// Whatever is done without asking the owner, nothing gets through that did not before.
#[test]
fn what_needs_no_question_never_opens_anything() {
    let mut random = Storm::new(7);
    let (mut harmless, mut opened) = (0, 0);
    for round in 0..60 {
        let mut d = Desk::new(800, 600);
        let draft = |random: &mut Storm| Draft {
            allow: random.below(2),
            out: random.below(2),
            program: [0, number_of(App::Files)][random.below(2) as usize],
            protocol: random.below(3),
            place: random.below(2),
            networks: random.below(3),
            ..Draft::PLAIN
        };
        for _ in 0..random.below(5) {
            let draft = draft(&mut random);
            guard::apply(&mut d, &Change::add(draft)).unwrap();
        }
        guard::apply(&mut d, &Change::new(guard::NETWORK, random.below(2))).unwrap();
        guard::apply(&mut d, &Change::new(guard::OUTGOING, random.below(2))).unwrap();
        for step in 0..12 {
            let what = 1 + random.below(5);
            let change = Change { what, number: random.below(2), draft: draft(&mut random) };
            let change = if what == guard::REMOVE {
                match guard::rule_at(&d, random.below(5)) {
                    Some((number, _)) => Change::new(what, number),
                    None => continue,
                }
            } else {
                change
            };
            let loosens = guard::loosens(&d, &change);
            let before = answers(&mut d);
            guard::apply(&mut d, &change).unwrap();
            let after = answers(&mut d);
            let opens = before.iter().zip(&after).any(|(before, after)| after > before);
            assert!(loosens || !opens, "{round}.{step}: {change:?}");
            harmless += !loosens as u32;
            opened += opens as u32;
        }
    }
    assert!(harmless > 100 && opened > 50, "{harmless} {opened}");
}

/// What the firewall says to many different connections: 0 for no, 1 to be asked, 2 for yes.
fn answers(d: &mut Desk) -> Vec<u32> {
    let mut all = Vec::new();
    for i in 0..16 {
        // One computer far away, and one on this network.
        let other = [b"203.0.113.80".as_slice(), b"192.0.2.9"][(i >> 3 & 1) as usize];
        let other = guard::address::parse(other).unwrap();
        let attempt = guard::Attempt {
            out: i & 1,
            program: number_of([App::Files, App::Notes][(i >> 1 & 1) as usize]),
            protocol: 1 + (i >> 2 & 1),
            port: 22,
            other: [other.high, other.low],
        };
        let answer = guard::check(d, &attempt).answer;
        all.push(if answer == guard::ASKS { 1 } else { answer * 2 });
    }
    all
}
