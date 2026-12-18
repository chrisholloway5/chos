//! The commands about accounts and groups, and about who a file belongs to. They have the names
//! from Linux and from Windows.

use chos_services::commands::Reply;
use chos_services::graph::take;
use chos_services::task::TASKS;
use chos_services::text::Page;
use chos_shell::accounts::{GROUPS, Problem, USERS};
use chos_shell::files::{Error, Id, Who};
use chos_shell::text::{Text, find_byte, same};

use super::{Line, is_admin, refuse, reply, say, say_about};
use crate::jobs::ROOT;
use crate::state::State;
use crate::words;
use crate::words::Words;

/// Does one of these commands. `None` if the line is something else.
pub fn run(state: &mut State, who: Who, folder: Id, line: &Line) -> Option<Reply> {
    if line.is(0, b"id") || line.is(0, b"groups") {
        return Some(id(state, who, line));
    }
    if line.is(0, b"useradd") {
        // Every account gets a home folder, so the option for it is fine too.
        let at = if line.is(1, b"-m") { 2 } else { 1 };
        return Some(add_user(state, who, line.get(at), line.count == at + 1));
    }
    if line.is(0, b"userdel") {
        let files_too = line.is(1, b"-r");
        let at = 1 + files_too as usize;
        let one = line.count == at + 1;
        return Some(remove_user(state, who, line.get(at), files_too, one));
    }
    let add = line.is(0, b"groupadd");
    if add || line.is(0, b"groupdel") {
        return Some(change_group(state, who, line.get(1), add, line.count == 2));
    }
    if line.is(0, b"usermod") || line.is(0, b"gpasswd") {
        return Some(membership(state, who, line));
    }
    if line.is(0, b"chown") || line.is(0, b"chgrp") {
        return Some(change_owner(state, who, folder, line));
    }
    if line.is(0, b"net") && line.is(1, b"user") {
        return Some(net_user(state, who, line));
    }
    if line.is(0, b"net") && line.is(1, b"localgroup") {
        return Some(net_group(state, who, line));
    }
    None
}

/// Turns the result of a change into an answer.
fn changed(state: &mut State, result: Result<(), Problem>, done: Words, name: &[u8]) -> Reply {
    match result {
        Ok(()) => say_about(state, 0, done, name),
        Err(problem) => say(state, 1, problem.text()),
    }
}

/// Adds something such as `10(admins)`.
fn add_numbered(number: u32, name: &[u8], page: &mut Page) {
    page.number(number as u64);
    page.push(b'(');
    page.add(name);
    page.push(b')');
}

fn id(state: &mut State, who: Who, line: &Line) -> Reply {
    if line.count > 2 {
        return say(state, 1, words!("Give one name at a time."));
    }
    let only_groups = line.is(0, b"groups");
    let apps = &mut state.apps;
    let (accounts, page) = (&apps.files.accounts, &mut apps.jobs.page);
    let row =
        if line.count == 2 { accounts.user(line.get(1)) } else { accounts.user_row(who.user) };
    let Some(row) = row else { return say(state, 1, Problem::NoUser.text()) };
    let user = &accounts.users[row];
    if !only_groups {
        page.add(b"uid=");
        add_numbered(user.number, user.name.bytes(), page);
        page.add(b" gid=");
        let own = accounts.group_row(user.group).unwrap_or(0);
        add_numbered(user.group, accounts.groups[own].name.bytes(), page);
        page.add(b" groups=");
    }
    let mut first = true;
    let mut group = 0;
    while group < GROUPS {
        if accounts.has_group(group) && accounts.is_in(row, group) {
            if !first {
                page.push(if only_groups { b' ' } else { b',' });
            }
            first = false;
            let one = &accounts.groups[group];
            if only_groups {
                page.add(one.name.bytes());
            } else {
                add_numbered(one.number, one.name.bytes(), page);
            }
        }
        group += 1;
    }
    page.push(b'\n');
    reply(0)
}

fn add_user(state: &mut State, who: Who, name: &[u8], one: bool) -> Reply {
    if !is_admin(state, who) {
        return refuse(state);
    }
    if !one {
        return say(state, 1, words!("Give just a name. There are no passwords yet."));
    }
    let files = &mut state.apps.files;
    let row = match files.accounts_mut().add_user(name) {
        Ok(row) => row,
        Err(problem) => return say(state, 1, problem.text()),
    };
    let new = files.accounts.who(row);
    if let Err(error) = files.add_home(new, name) {
        // Without a home there is no account.
        let _ = files.accounts_mut().remove_user(row);
        if error == Error::Exists {
            let text = words!("The files of an older account with this name are still here: ");
            return say_about(state, 1, text, name);
        }
        return say(state, 1, error.text());
    }
    say_about(state, 0, words!("Added the account: "), name)
}

fn remove_user(state: &mut State, who: Who, name: &[u8], files_too: bool, one: bool) -> Reply {
    if !is_admin(state, who) {
        return refuse(state);
    }
    if !one {
        return say(state, 1, words!("Use: userdel [-r] NAME"));
    }
    let Some(row) = state.apps.files.accounts.user(name) else {
        return say(state, 1, Problem::NoUser.text());
    };
    if state.apps.files.accounts.users[row].number == who.user {
        return say(state, 1, words!("You cannot remove the account that you are using."));
    }
    let used = used_by(state, name);
    if !used.is_empty() {
        return say_about(state, 1, words!("This runs with it, so it has to stay: "), used.bytes());
    }
    if let Err(problem) = state.apps.files.accounts_mut().remove_user(row) {
        return say(state, 1, problem.text());
    }
    if !files_too {
        let text = words!("Removed the account, and kept its files: ");
        return say_about(state, 0, text, name);
    }
    let files = &mut state.apps.files;
    let homes = files.find(ROOT, Id::TOP, b"/home").unwrap_or(Id::NONE);
    if let Ok(home) = files.find(ROOT, homes, name) {
        let _ = files.remove_tree(ROOT, home);
    }
    say_about(state, 0, words!("Removed the account and its files: "), name)
}

/// The first service or task that runs as this account. Empty if there is none.
fn used_by(state: &State, account: &[u8]) -> Text<32> {
    let engine = state.apps.jobs.engine();
    let mut found = Text::new();
    let mut look = engine.installed();
    while look != 0 && found.is_empty() {
        let about = &engine.services[take(&mut look)].about;
        if same(about.account.bytes(), account) {
            found.set(about.name.bytes());
        }
    }
    let mut t = 0;
    while t < TASKS && found.is_empty() {
        let about = &engine.tasks[t].about;
        if engine.has_task(t) && same(about.account.bytes(), account) {
            found.set(about.name.bytes());
        }
        t += 1;
    }
    found
}

fn change_group(state: &mut State, who: Who, name: &[u8], add: bool, one: bool) -> Reply {
    if !is_admin(state, who) {
        return refuse(state);
    }
    if !one {
        return say(state, 1, words!("Give one name at a time."));
    }
    let accounts = state.apps.files.accounts_mut();
    if add {
        let result = match accounts.add_group(name) {
            Ok(_) => Ok(()),
            Err(problem) => Err(problem),
        };
        return changed(state, result, words!("Added the group: "), name);
    }
    let result = match accounts.group(name) {
        Some(row) => accounts.remove_group(row),
        None => Err(Problem::NoGroup),
    };
    changed(state, result, words!("Removed the group: "), name)
}

/// Puts an account in a group, or takes it out.
fn put(state: &mut State, who: Who, user: &[u8], group: &[u8], on: bool) -> Reply {
    if !is_admin(state, who) {
        return refuse(state);
    }
    let accounts = state.apps.files.accounts_mut();
    let result = match (accounts.user(user), accounts.group(group)) {
        (None, _) => Err(Problem::NoUser),
        (_, None) => Err(Problem::NoGroup),
        (Some(user), Some(group)) if on => accounts.join(user, group),
        (Some(user), Some(group)) => accounts.leave(user, group),
    };
    let done = if on { words!("Now in the group: ") } else { words!("No longer in the group: ") };
    changed(state, result, done, user)
}

fn membership(state: &mut State, who: Who, line: &Line) -> Reply {
    if line.is(0, b"usermod") {
        if line.count != 4 || !same(line.get(1), b"-aG") {
            return say(state, 1, words!("Use: usermod -aG GROUP USER"));
        }
        return put(state, who, line.get(3), line.get(2), true);
    }
    let on = line.is(1, b"-a");
    if line.count != 4 || !on && !line.is(1, b"-d") {
        return say(state, 1, words!("Use: gpasswd -a USER GROUP, or gpasswd -d USER GROUP"));
    }
    put(state, who, line.get(2), line.get(3), on)
}

fn net_user(state: &mut State, who: Who, line: &Line) -> Reply {
    let one = line.count == 4;
    if line.is(line.count - 1, b"/add") {
        return add_user(state, who, line.get(2), one);
    }
    if line.is(line.count - 1, b"/delete") {
        return remove_user(state, who, line.get(2), false, one);
    }
    if line.count != 2 {
        return say(state, 2, words!("Use: net user, or net user NAME /add or /delete"));
    }
    let apps = &mut state.apps;
    let (accounts, page) = (&apps.files.accounts, &mut apps.jobs.page);
    page.add(b"Accounts on this PC:\n\n");
    let mut i = 0;
    while i < USERS {
        if accounts.has_user(i) {
            list_one(accounts.users[i].name.bytes(), page);
        }
        i += 1;
    }
    reply(0)
}

fn list_one(name: &[u8], page: &mut Page) {
    page.add(b"  ");
    page.add(name);
    page.push(b'\n');
}

fn net_group(state: &mut State, who: Who, line: &Line) -> Reply {
    let add = line.is(line.count - 1, b"/add");
    if add || line.is(line.count - 1, b"/delete") {
        return match line.count {
            4 => change_group(state, who, line.get(2), add, true),
            5 => put(state, who, line.get(3), line.get(2), add),
            _ => say(state, 2, words!("Use: net localgroup GROUP [USER] /add or /delete")),
        };
    }
    let apps = &mut state.apps;
    let (accounts, page) = (&apps.files.accounts, &mut apps.jobs.page);
    if line.count == 2 {
        page.add(b"Groups on this PC:\n\n");
        let mut i = 0;
        while i < GROUPS {
            if accounts.has_group(i) {
                list_one(accounts.groups[i].name.bytes(), page);
            }
            i += 1;
        }
        return reply(0);
    }
    let Some(group) = accounts.group(line.get(2)) else {
        return say(state, 2, Problem::NoGroup.text());
    };
    page.add(b"Members:\n\n");
    let mut i = 0;
    while i < USERS {
        if accounts.has_user(i) && accounts.is_in(i, group) {
            list_one(accounts.users[i].name.bytes(), page);
        }
        i += 1;
    }
    reply(0)
}

/// `chown` and `chgrp`. As everywhere, only administrators may give files away.
fn change_owner(state: &mut State, who: Who, folder: Id, line: &Line) -> Reply {
    if line.count != 3 {
        return say(state, 1, words!("Use: chown USER[:GROUP] NAME, or chgrp GROUP NAME"));
    }
    if !is_admin(state, who) {
        return refuse(state);
    }
    let files = &mut state.apps.files;
    let (id, info) = match files.find(who, folder, line.get(2)) {
        Ok(id) => (id, files.info(id)),
        Err(error) => return say(state, 1, error.text()),
    };
    let Ok(info) = info else { return say(state, 1, Error::Gone.text()) };
    let mut owner = Who { user: info.owner, group: info.group };
    let word = line.get(1);
    let only_group = line.is(0, b"chgrp");
    let split = if only_group { 0 } else { find_byte(word, b':') };
    if split > 0 {
        let Some(row) = files.accounts.user(&word[..split]) else {
            return say(state, 1, Problem::NoUser.text());
        };
        owner.user = files.accounts.users[row].number;
    }
    let from = if only_group { 0 } else { (split + 1).min(word.len()) };
    if from < word.len() {
        let Some(row) = files.accounts.group(&word[from..]) else {
            return say(state, 1, Problem::NoGroup.text());
        };
        owner.group = files.accounts.groups[row].number;
    }
    match files.set_owner(ROOT, id, owner) {
        Ok(()) => reply(0),
        Err(error) => say(state, 1, error.text()),
    }
}
