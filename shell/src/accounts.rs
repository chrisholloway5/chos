//! Accounts and groups: who can own files, and who belongs to what.
//!
//! There are no passwords yet, so this keeps people from each other's files by mistake and
//! says who a service runs as. It does not stop someone who sits at the keyboard.

use crate::files::{ADMIN, Who};
use crate::text::{Text, same};

pub const USERS: usize = 16;
pub const GROUPS: usize = 32;

/// Whoever is in this group may manage services, accounts and everyone's files.
pub const ADMINS: u32 = 10;
/// The first number for an account that a person makes.
const FIRST: u32 = 1000;

pub type Name = Text<32>;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct User {
    /// Empty if the row is free.
    pub name: Name,
    pub number: u32,
    /// The number of its own group, which files that it makes belong to.
    pub group: u32,
    /// The other groups it is in: one bit for each row of [`Accounts::groups`].
    pub member_of: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Group {
    /// Empty if the row is free.
    pub name: Name,
    pub number: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Problem {
    BadName = 1,
    Taken,
    Full,
    NoUser,
    NoGroup,
    BuiltIn,
    OwnGroup,
    LastAdmin,
    Already,
    NotMember,
}

impl Problem {
    pub fn text(self) -> &'static [u8] {
        match self {
            Problem::BadName => {
                b"A name has up to 32 of a to z, 0 to 9, - and _, and starts with a letter."
            }
            Problem::Taken => b"This name is already in use.",
            Problem::Full => b"There is no room for more.",
            Problem::NoUser => b"There is no account with this name.",
            Problem::NoGroup => b"There is no group with this name.",
            Problem::BuiltIn => b"chos itself needs this one.",
            Problem::OwnGroup => b"An account is always in its own group.",
            Problem::LastAdmin => b"At least one person has to stay an administrator.",
            Problem::Already => b"It already is in this group.",
            Problem::NotMember => b"It is not in this group.",
        }
    }
}

/// Zeroed memory, then [`Accounts::start`].
#[repr(C)]
pub struct Accounts {
    pub users: [User; USERS],
    pub groups: [Group; GROUPS],
    /// Numbers go up and are never used again, so the files of a removed account do not go
    /// to the next one.
    next: u32,
    unused: u32,
}

/// Names end up in paths and in lists with commas, so only plain ones are possible.
fn is_name(name: &[u8]) -> bool {
    if name.is_empty() || name.len() > 32 || !name[0].is_ascii_lowercase() {
        return false;
    }
    let mut i = 0;
    while i < name.len() {
        let byte = name[i];
        let good = byte.is_ascii_lowercase() || byte.is_ascii_digit();
        if !good && byte != b'-' && byte != b'_' {
            return false;
        }
        i += 1;
    }
    true
}

impl Accounts {
    /// Only what every PC has.
    pub fn start(&mut self) {
        let mut i = 0;
        while i < USERS {
            self.users[i] = User { name: Name::new(), number: 0, group: 0, member_of: 0 };
            i += 1;
        }
        let mut i = 0;
        while i < GROUPS {
            self.groups[i] = Group { name: Name::new(), number: 0 };
            i += 1;
        }
        self.next = FIRST;
        self.users[0].name.set(b"root");
        self.groups[0].name.set(b"root");
        self.groups[1].name.set(b"admins");
        self.groups[1].number = ADMINS;
        // Everybody who uses the PC, but not root.
        self.groups[2].name.set(b"users");
        self.groups[2].number = 100;
    }

    pub fn has_user(&self, row: usize) -> bool {
        row < USERS && !self.users[row].name.is_empty()
    }

    pub fn user_count(&self) -> u32 {
        let (mut count, mut row) = (0, 0);
        while row < USERS {
            count += self.has_user(row) as u32;
            row += 1;
        }
        count
    }

    pub fn group_count(&self) -> u32 {
        let (mut count, mut row) = (0, 0);
        while row < GROUPS {
            count += self.has_group(row) as u32;
            row += 1;
        }
        count
    }

    pub fn has_group(&self, row: usize) -> bool {
        row < GROUPS && !self.groups[row].name.is_empty()
    }

    /// The row of an account with this name.
    pub fn user(&self, name: &[u8]) -> Option<usize> {
        let mut i = 0;
        while i < USERS {
            if self.has_user(i) && same(self.users[i].name.bytes(), name) {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    pub fn group(&self, name: &[u8]) -> Option<usize> {
        let mut i = 0;
        while i < GROUPS {
            if self.has_group(i) && same(self.groups[i].name.bytes(), name) {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    pub fn user_row(&self, number: u32) -> Option<usize> {
        let mut i = 0;
        while i < USERS {
            if self.has_user(i) && self.users[i].number == number {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    pub fn group_row(&self, number: u32) -> Option<usize> {
        let mut i = 0;
        while i < GROUPS {
            if self.has_group(i) && self.groups[i].number == number {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    /// Adds the name of an account, or its number if it is gone.
    pub fn write_user<const N: usize>(&self, number: u32, out: &mut Text<N>) {
        match self.user_row(number) {
            Some(row) => out.add(self.users[row].name.bytes()),
            None => out.number(number as u64),
        }
    }

    pub fn write_group<const N: usize>(&self, number: u32, out: &mut Text<N>) {
        match self.group_row(number) {
            Some(row) => out.add(self.groups[row].name.bytes()),
            None => out.number(number as u64),
        }
    }

    /// Who the account in this row is, for the file tree.
    pub fn who(&self, row: usize) -> Who {
        Who { user: self.users[row].number, group: self.users[row].group }
    }

    pub fn is_in(&self, user: usize, group: usize) -> bool {
        self.users[user].group == self.groups[group].number
            || self.users[user].member_of >> group & 1 != 0
    }

    /// The same for numbers, which is what files keep.
    pub fn is_member(&self, user: u32, group: u32) -> bool {
        match (self.user_row(user), self.group_row(group)) {
            (Some(user), Some(group)) => self.is_in(user, group),
            _ => false,
        }
    }

    pub fn is_admin(&self, user: u32) -> bool {
        user == ADMIN || self.is_member(user, ADMINS)
    }

    /// True if an account with this name could be made.
    pub fn check_new(&self, name: &[u8]) -> Result<(), Problem> {
        if !is_name(name) {
            return Err(Problem::BadName);
        }
        if self.user(name).is_some() || self.group(name).is_some() {
            return Err(Problem::Taken);
        }
        if self.free_user() == USERS || self.free_group() == GROUPS {
            return Err(Problem::Full);
        }
        Ok(())
    }

    fn free_user(&self) -> usize {
        let mut row = 0;
        while row < USERS && self.has_user(row) {
            row += 1;
        }
        row
    }

    fn free_group(&self) -> usize {
        let mut row = 0;
        while row < GROUPS && self.has_group(row) {
            row += 1;
        }
        row
    }

    /// Makes an account with a group of its own, as Linux does. Returns its row.
    pub fn add_user(&mut self, name: &[u8]) -> Result<usize, Problem> {
        self.check_new(name)?;
        let who = Who { user: self.next, group: self.next };
        Ok(self.add_known(who, name))
    }

    /// The same for someone who has a number already. Does nothing if there is no room.
    pub(crate) fn add_known(&mut self, who: Who, name: &[u8]) -> usize {
        let (row, group) = (self.free_user(), self.free_group());
        if row == USERS || group == GROUPS || self.user_row(who.user).is_some() {
            return 0;
        }
        let user = &mut self.users[row];
        user.name.set(name);
        user.number = who.user;
        user.group = who.group;
        user.member_of = 1 << 2; // users
        if self.group_row(who.group).is_none() {
            self.groups[group].name.set(name);
            self.groups[group].number = who.group;
        }
        let highest = if who.user > who.group { who.user } else { who.group };
        if highest >= self.next {
            self.next = highest + 1;
        }
        row
    }

    /// Removes an account and its own group. Its files stay, with only a number.
    pub fn remove_user(&mut self, row: usize) -> Result<(), Problem> {
        if !self.has_user(row) {
            return Err(Problem::NoUser);
        }
        if self.users[row].number == ADMIN {
            return Err(Problem::BuiltIn);
        }
        if self.is_last_admin(row) {
            return Err(Problem::LastAdmin);
        }
        if let Some(own) = self.group_row(self.users[row].group) {
            self.empty_group(own);
        }
        self.users[row] = User { name: Name::new(), number: 0, group: 0, member_of: 0 };
        Ok(())
    }

    /// True if nobody else could manage the PC. `root` does not count, because nobody can
    /// sign in as that.
    pub fn is_last_admin(&self, row: usize) -> bool {
        if !self.is_admin(self.users[row].number) {
            return false;
        }
        let mut i = 1;
        while i < USERS {
            if i != row && self.has_user(i) && self.is_admin(self.users[i].number) {
                return false;
            }
            i += 1;
        }
        true
    }

    fn empty_group(&mut self, group: usize) {
        self.groups[group] = Group { name: Name::new(), number: 0 };
        let mut i = 0;
        while i < USERS {
            self.users[i].member_of &= !(1 << group);
            i += 1;
        }
    }

    pub fn add_group(&mut self, name: &[u8]) -> Result<usize, Problem> {
        self.check_new(name)?;
        let row = self.free_group();
        self.groups[row].name.set(name);
        self.groups[row].number = self.next;
        self.next += 1;
        Ok(row)
    }

    /// The account that this is the own group of.
    pub fn owner_of(&self, group: usize) -> Option<usize> {
        let mut i = 0;
        while i < USERS {
            if self.has_user(i) && self.users[i].group == self.groups[group].number {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    pub fn remove_group(&mut self, row: usize) -> Result<(), Problem> {
        if !self.has_group(row) {
            return Err(Problem::NoGroup);
        }
        if self.groups[row].number < FIRST {
            return Err(Problem::BuiltIn);
        }
        if self.owner_of(row).is_some() {
            return Err(Problem::OwnGroup);
        }
        self.empty_group(row);
        Ok(())
    }

    pub fn join(&mut self, user: usize, group: usize) -> Result<(), Problem> {
        if self.is_in(user, group) {
            return Err(Problem::Already);
        }
        self.users[user].member_of |= 1 << group;
        Ok(())
    }

    pub fn leave(&mut self, user: usize, group: usize) -> Result<(), Problem> {
        if self.users[user].group == self.groups[group].number {
            return Err(Problem::OwnGroup);
        }
        if !self.is_in(user, group) {
            return Err(Problem::NotMember);
        }
        if self.groups[group].number == ADMINS && self.is_last_admin(user) {
            return Err(Problem::LastAdmin);
        }
        self.users[user].member_of &= !(1 << group);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> Box<Accounts> {
        // SAFETY: all zero bytes are valid.
        let mut accounts: Box<Accounts> = Box::new(unsafe { core::mem::zeroed() });
        accounts.start();
        let me = accounts.add_known(Who { user: 1000, group: 1000 }, b"me");
        accounts.join(me, 1).unwrap();
        accounts
    }

    #[test]
    fn an_account_has_a_number_that_is_never_used_again() {
        let mut a = fresh();
        let anna = a.add_user(b"anna").unwrap();
        assert_eq!(a.who(anna), Who { user: 1001, group: 1001 });
        assert!(a.is_member(1001, 100) && !a.is_admin(1001));
        a.remove_user(anna).unwrap();
        assert!(a.user(b"anna").is_none() && a.group(b"anna").is_none());
        let bob = a.add_user(b"bob").unwrap();
        assert_eq!(a.users[bob].number, 1002);
        let mut out = Text::<32>::new();
        a.write_user(1001, &mut out);
        assert_eq!(out.bytes(), b"1001");
    }

    #[test]
    fn names_are_checked() {
        let mut a = fresh();
        for bad in [&b""[..], b"1st", b"-x", b"Anna", b"a b", b"a/b", b"a,b", &[b'a'; 33]] {
            assert_eq!(a.add_user(bad), Err(Problem::BadName), "{bad:?}");
        }
        assert_eq!(a.add_user(b"me"), Err(Problem::Taken));
        assert_eq!(a.add_group(b"admins"), Err(Problem::Taken));
        for i in 0..14 {
            a.add_user(format!("u{i}").as_bytes()).unwrap();
        }
        assert_eq!(a.add_user(b"more"), Err(Problem::Full));
    }

    #[test]
    fn someone_always_stays_in_charge() {
        let mut a = fresh();
        let me = a.user(b"me").unwrap();
        assert_eq!(a.leave(me, 1), Err(Problem::LastAdmin));
        assert_eq!(a.remove_user(me), Err(Problem::LastAdmin));
        assert_eq!(a.remove_user(0), Err(Problem::BuiltIn));
        let anna = a.add_user(b"anna").unwrap();
        a.join(anna, 1).unwrap();
        assert_eq!(a.join(anna, 1), Err(Problem::Already));
        a.leave(me, 1).unwrap();
        assert!(!a.is_admin(1000) && a.is_admin(1001));
    }

    #[test]
    fn a_removed_group_has_no_members_left() {
        let mut a = fresh();
        let team = a.add_group(b"team").unwrap();
        a.join(1, team).unwrap();
        assert_eq!(a.leave(1, a.group(b"me").unwrap()), Err(Problem::OwnGroup));
        assert_eq!(a.remove_group(a.group(b"me").unwrap()), Err(Problem::OwnGroup));
        assert_eq!(a.remove_group(1), Err(Problem::BuiltIn));
        a.remove_group(team).unwrap();
        let other = a.add_group(b"other").unwrap();
        assert_eq!(other, team, "the row is used again");
        assert!(!a.is_in(1, other), "but nobody is in it");
    }
}
