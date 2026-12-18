//! A window that opens in the memory of one that was closed must not show its past.

use super::*;

#[test]
fn a_new_session_remembers_nothing_of_the_old_one() {
    let mut pc = Pc::new();
    pc.run("echo secret");
    for c in "half typed".bytes() {
        pc.terminal.type_letter(c as u32);
    }
    let who = pc.terminal.shell.who;
    pc.terminal.start(&pc.files, who, b"me", 80, 24);
    assert!(pc.terminal.console.line().is_empty());
    assert!(!pc.terminal.console.text().contains("secret"));
    pc.terminal.press(crate::console::Key::Up, false, &mut pc.files, &mut pc.system);
    assert!(pc.terminal.console.line().is_empty());
}
