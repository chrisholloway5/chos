use super::*;
use crate::files::*;

fn new_files() -> Box<Files> {
    let mut files: Box<Files> = zeroed();
    files.start(NOW);
    files.add_home(ME, b"me").unwrap();
    files
}

fn find(files: &Files, path: &str) -> Result<Id, Error> {
    files.find(ME, Id::TOP, path.as_bytes())
}

fn path(files: &Files, id: Id, style: Style) -> String {
    let mut text = Text::new();
    files.path(id, style, &mut text).unwrap();
    String::from_utf8(text.bytes().to_vec()).unwrap()
}

#[test]
fn both_path_styles_reach_the_same_file() {
    let mut files = new_files();
    let home = find(&files, "/home/me").unwrap();
    let notes = files.create(ME, home, b"Notes.txt", FILE).unwrap();
    for same in [
        "/home/me/Notes.txt",
        "C:\\Users\\me\\Notes.txt",
        "c:/users/ME/notes.TXT",
        "\\home/me\\Notes.txt",
        "/Users/me//./Notes.txt",
        "/home/me/Documents/../Notes.txt",
        "/../../home/me/Notes.txt",
        "C:\\..\\..\\Users\\me\\Notes.txt",
    ] {
        assert_eq!(find(&files, same), Ok(notes), "{same}");
    }
    assert_eq!(files.find(ME, home, b"notes.txt"), Ok(notes));
    assert_eq!(files.find(ME, home, b"C:notes.txt"), Ok(notes));
    assert_eq!(files.find(ME, home, b"C:"), Ok(home));
    assert_eq!(path(&files, notes, Style::Linux), "/home/me/Notes.txt");
    assert_eq!(path(&files, notes, Style::Windows), "C:\\Users\\me\\Notes.txt");
    assert_eq!(path(&files, Id::TOP, Style::Linux), "/");
    assert_eq!(path(&files, Id::TOP, Style::Windows), "C:\\");
}

#[test]
fn bad_paths_are_refused() {
    let files = new_files();
    assert_eq!(find(&files, "D:\\x"), Err(Error::NoDrive));
    assert_eq!(find(&files, "\\\\server\\share"), Err(Error::NoNetwork));
    assert_eq!(find(&files, ""), Err(Error::NotFound));
    assert_eq!(find(&files, "/home/nobody/x"), Err(Error::NotFound));
    assert_eq!(find(&files, &"/a".repeat(300)), Err(Error::PathTooLong));
    assert_eq!(find(&files, &format!("/{}", "n".repeat(300))), Err(Error::NotFound));
}

#[test]
fn users_is_always_home() {
    let mut files = new_files();
    assert_eq!(files.create(ROOT, Id::TOP, b"Users", FOLDER), Err(Error::Exists));
    let home = find(&files, "/home").unwrap();
    files.move_to(ROOT, home, Id::TOP, b"old", false).unwrap();
    // The name that is made is the one that is looked for.
    let users = files.create(ROOT, Id::TOP, b"Users", FOLDER).unwrap();
    assert_eq!(files.name(users), b"home");
    assert_eq!(find(&files, "/users"), Ok(users));
    // Only in the top folder.
    let other = files.create(ROOT, users, b"Users", FOLDER).unwrap();
    assert_eq!(files.name(other), b"Users");
    files.assert_sound();
}

#[test]
fn names_that_would_not_work_everywhere_are_refused() {
    for bad in ["", ".", "..", "a/b", "a\\b", "a:b", "a*", "a?", "\"", "<", ">", "|", "a.", "a "] {
        assert_eq!(check_name(bad.as_bytes()), Err(Error::BadName), "{bad}");
    }
    for bad in [&b"a\nb"[..], b"\x7f", b"\xff", b"\xc3", b"\xed\xa0\x80", b"\xc0\x80"] {
        assert_eq!(check_name(bad), Err(Error::BadName), "{bad:?}");
    }
    for good in [".hidden", "a b", "caf\u{e9}", "\u{1f600}", "$x%y'z&;", &"n".repeat(64)] {
        assert_eq!(check_name(good.as_bytes()), Ok(()), "{good}");
    }
    assert_eq!(check_name(&[b'n'; 65]), Err(Error::NameTooLong));
}

#[test]
fn permissions_are_enforced() {
    let mut files = new_files();
    let home = find(&files, "/home/me").unwrap();
    let secret = files.create(ME, home, b"secret", FILE).unwrap();
    files.write(ME, secret, 0, b"hello").unwrap();
    let mut out = [0; 8];

    // The home folder is 750: the group may look, others may not even pass.
    assert_eq!(files.find(FRIEND, Id::TOP, b"/home/me/secret"), Ok(secret));
    assert_eq!(files.find(STRANGER, Id::TOP, b"/home/me/secret"), Err(Error::NotAllowed));
    assert_eq!(files.first(STRANGER, home), Err(Error::NotAllowed));
    assert_eq!(files.walk(STRANGER, home, home, true), Err(Error::NotAllowed));

    // The file is 644.
    assert_eq!(files.read(FRIEND, secret, 0, &mut out), Ok(5));
    assert_eq!(files.write(FRIEND, secret, 0, b"x"), Err(Error::NotAllowed));
    assert_eq!(files.cut_to(FRIEND, secret, 0), Err(Error::NotAllowed));
    assert_eq!(files.touch(FRIEND, secret), Err(Error::NotAllowed));
    files.set_mode(ME, secret, 0o600).unwrap();
    assert_eq!(files.read(FRIEND, secret, 0, &mut out), Err(Error::NotAllowed));
    assert_eq!(files.read(ROOT, secret, 0, &mut out), Ok(5));

    // Only the first group that applies counts, even if a later one allows more.
    files.set_mode(ME, secret, 0o066).unwrap();
    assert_eq!(files.read(ME, secret, 0, &mut out), Err(Error::NotAllowed));
    assert_eq!(files.read(FRIEND, secret, 0, &mut out), Ok(5));

    // Changing a folder needs write and pass on that folder, not on the file.
    assert_eq!(files.remove(FRIEND, secret), Err(Error::NotAllowed));
    assert_eq!(files.recycle(FRIEND, secret), Err(Error::NotAllowed));
    assert_eq!(files.create(FRIEND, home, b"x", FILE), Err(Error::NotAllowed));
    assert_eq!(files.move_to(FRIEND, secret, home, b"x", false), Err(Error::NotAllowed));
    files.set_mode(ME, home, 0o770).unwrap();
    files.move_to(FRIEND, secret, home, b"x", false).unwrap();

    // Only the owner changes the mode, and only user 0 the owner.
    assert_eq!(files.set_mode(FRIEND, secret, 0o777), Err(Error::NotAllowed));
    assert_eq!(files.set_owner(ME, secret, FRIEND), Err(Error::NotAllowed));
    assert_eq!(files.set_mode(ME, secret, 0o4755), Err(Error::BadMode));

    // Nobody can touch the top folder.
    assert_eq!(files.remove(ROOT, Id::TOP), Err(Error::NotAllowed));
    assert_eq!(files.recycle(ROOT, Id::TOP), Err(Error::NotAllowed));
    assert_eq!(files.create(ME, Id::TOP, b"x", FILE), Err(Error::NotAllowed));
}

#[test]
fn in_tmp_people_can_only_remove_their_own_things() {
    let mut files = new_files();
    let tmp = find(&files, "/tmp").unwrap();
    let mine = files.create(ME, tmp, b"mine", FILE).unwrap();
    let theirs = files.create(STRANGER, tmp, b"theirs", FILE).unwrap();
    assert_eq!(files.remove(STRANGER, mine), Err(Error::NotAllowed));
    assert_eq!(files.move_to(STRANGER, mine, tmp, b"x", false), Err(Error::NotAllowed));
    assert_eq!(files.move_to(STRANGER, theirs, tmp, b"mine", true), Err(Error::NotAllowed));
    files.remove(STRANGER, theirs).unwrap();
    files.remove(ME, mine).unwrap();
}

#[test]
fn a_full_disk_fails_cleanly_and_recovers() {
    let mut files = new_files();
    let home = find(&files, "/home/me").unwrap();
    let big = files.create(ME, home, b"big", FILE).unwrap();
    let block = [7u8; BLOCK];
    for i in 0..BLOCKS {
        files.write(ME, big, i * BLOCK, &block).unwrap();
    }
    assert_eq!(files.usage().blocks as usize, BLOCKS);
    let before = files.info(big).unwrap();
    assert_eq!(files.write(ME, big, BLOCKS * BLOCK, b"x"), Err(Error::DiskFull));
    assert_eq!(files.info(big).unwrap(), before);
    let small = files.create(ME, home, b"small", FILE).unwrap();
    assert_eq!(files.write(ME, small, 0, b"x"), Err(Error::DiskFull));
    // Writing over what is there still works.
    files.write(ME, big, 5, b"yes").unwrap();
    // The bin does not free anything, and emptying it does.
    files.recycle(ME, big).unwrap();
    assert_eq!(files.write(ME, small, 0, b"x"), Err(Error::DiskFull));
    files.remove(ME, big).unwrap();
    files.write(ME, small, 0, b"x").unwrap();
    assert_eq!(files.usage().blocks, 1);
    files.assert_sound();
}

#[test]
fn too_many_files_fails_cleanly() {
    let mut files = new_files();
    let tmp = find(&files, "/tmp").unwrap();
    let mut made = Vec::new();
    let error = loop {
        match files.create(ME, tmp, format!("f{}", made.len()).as_bytes(), FILE) {
            Ok(id) => made.push(id),
            Err(error) => break error,
        }
    };
    assert_eq!(error, Error::TooManyFiles);
    assert_eq!(files.usage().entries as usize, ENTRIES);
    files.remove(ME, made[3]).unwrap();
    let new = files.create(ME, tmp, b"again", FILE).unwrap();
    // The space is used again, but the old handle does not reach the new file.
    assert_eq!(made[3].number(), new.number());
    assert_eq!(files.info(made[3]), Err(Error::Gone));
    assert!(files.info(new).is_ok());
    files.assert_sound();
}

#[test]
fn an_entry_retires_when_its_numbers_run_out() {
    let mut files = new_files();
    let tmp = find(&files, "/tmp").unwrap();
    files.age_next_entry();
    let last = files.create(ME, tmp, b"a", FILE).unwrap();
    files.remove(ME, last).unwrap();
    let next = files.create(ME, tmp, b"b", FILE).unwrap();
    assert_ne!(last.number(), next.number());
    assert_eq!(files.info(last), Err(Error::Gone));
    files.assert_sound();
}

#[test]
fn wiping_makes_old_handles_stale() {
    let mut files = new_files();
    let old = find(&files, "/home/me").unwrap();
    files.start(NOW);
    files.add_home(ME, b"me").unwrap();
    assert_eq!(files.info(old), Err(Error::Gone));
    files.assert_sound();
}

#[test]
fn paths_have_a_limit_that_moving_cannot_get_around() {
    let mut files = new_files();
    let name = [b'n'; NAME_MAX];
    let mut at = find(&files, "/tmp").unwrap();
    let mut chain = Vec::new();
    while let Ok(next) = files.create(ME, at, &name, FOLDER) {
        chain.push(next);
        at = next;
    }
    assert_eq!(files.create(ME, at, &name, FOLDER), Err(Error::PathTooLong));
    // The very last byte can be used, and not one more.
    let room = PATH_MAX - path(&files, at, Style::Linux).len() - 1;
    assert_eq!(files.create(ME, at, &name[..room + 1], FILE), Err(Error::PathTooLong));
    let at = files.create(ME, at, &name[..room], FILE).unwrap();
    assert_eq!(files.find(ME, Id::TOP, path(&files, at, Style::Windows).as_bytes()), Ok(at));
    // A tall folder cannot be moved to where its deepest file would not fit.
    let home = find(&files, "/home/me/Documents").unwrap();
    assert_eq!(files.move_to(ME, chain[0], home, &name, false), Err(Error::PathTooLong));
    files.move_to(ME, chain[0], home, b"n", false).unwrap();
    assert!(path(&files, at, Style::Windows).len() <= PATH_TEXT);
    files.assert_sound();
}

#[test]
fn a_folder_cannot_go_inside_itself() {
    let mut files = new_files();
    let home = find(&files, "/home/me").unwrap();
    let a = files.create(ME, home, b"a", FOLDER).unwrap();
    let b = files.create(ME, a, b"b", FOLDER).unwrap();
    assert_eq!(files.move_to(ME, a, b, b"x", false), Err(Error::IntoItself));
    assert_eq!(files.move_to(ME, a, a, b"x", false), Err(Error::IntoItself));
    // Only changing the capitals is fine.
    files.move_to(ME, a, home, b"A", false).unwrap();
    assert_eq!(files.name(a), b"A");
}

#[test]
fn replacing_only_works_for_files() {
    let mut files = new_files();
    let home = find(&files, "/home/me").unwrap();
    let a = files.create(ME, home, b"a", FILE).unwrap();
    let b = files.create(ME, home, b"b", FILE).unwrap();
    let folder = files.create(ME, home, b"f", FOLDER).unwrap();
    assert_eq!(files.move_to(ME, a, home, b"b", false), Err(Error::Exists));
    assert_eq!(files.move_to(ME, a, home, b"f", true), Err(Error::IsFolder));
    assert_eq!(files.move_to(ME, folder, home, b"a", true), Err(Error::NotFolder));
    files.move_to(ME, a, home, b"b", true).unwrap();
    assert_eq!(files.info(b), Err(Error::Gone));
    assert_eq!(find(&files, "/home/me/b"), Ok(a));
    files.assert_sound();
}

#[test]
fn the_bin_gives_things_back() {
    let mut files = new_files();
    let home = find(&files, "/home/me").unwrap();
    let folder = files.create(ME, home, b"f", FOLDER).unwrap();
    let inside = files.create(ME, folder, b"x", FILE).unwrap();
    files.write(ME, inside, 0, b"keep").unwrap();
    files.recycle(ME, folder).unwrap();
    assert_eq!(find(&files, "/home/me/f"), Err(Error::NotFound));
    assert!(!files.is_there(inside));
    // Nothing can be changed in there, and nobody else sees it.
    assert_eq!(files.create(ME, folder, b"y", FILE), Err(Error::Gone));
    assert_eq!(files.write(ME, inside, 0, b"no"), Err(Error::Gone));
    assert_eq!(files.locate(ME, folder, b"x"), Err(Error::Gone));
    assert_eq!(files.recycle(ME, inside), Err(Error::Gone));
    assert_eq!(files.first_in_bin(ME), folder);
    assert_eq!(files.first_in_bin(FRIEND), Id::NONE);
    assert_eq!(files.restore(FRIEND, folder), Err(Error::NotAllowed));
    assert_eq!(files.remove(FRIEND, folder), Err(Error::NotAllowed));

    files.restore(ME, folder).unwrap();
    assert_eq!(contents(&files, find(&files, "/home/me/f/x").unwrap()), b"keep");
    assert_eq!(files.restore(ME, folder), Err(Error::NotFound));

    // If the name is taken, or the folder is gone, it can go somewhere else.
    files.recycle(ME, inside).unwrap();
    files.create(ME, folder, b"X", FILE).unwrap();
    assert_eq!(files.restore(ME, inside), Err(Error::Exists));
    files.recycle(ME, folder).unwrap();
    assert_eq!(files.restore(ME, inside), Err(Error::OldFolderGone));
    files.restore_to(ME, inside, home, b"saved").unwrap();
    assert_eq!(find(&files, "/home/me/saved"), Ok(inside));
    files.assert_sound();
}

#[test]
fn a_new_file_never_shows_old_contents() {
    let mut files = new_files();
    let tmp = find(&files, "/tmp").unwrap();
    let old = files.create(ME, tmp, b"old", FILE).unwrap();
    files.write(ME, old, 0, &[b's'; 3000]).unwrap();
    files.remove(ME, old).unwrap();
    let new = files.create(STRANGER, tmp, b"new", FILE).unwrap();
    assert_eq!(files.write(STRANGER, new, 1, b"x"), Err(Error::BadOffset));
    files.write(STRANGER, new, 0, b"x").unwrap();
    assert_eq!(contents(&files, new), b"x");
}

// ---- Checking against a simple model ----

/// The same rules, written the simple way with the standard library.
struct Model {
    nodes: Vec<Node>,
}

#[derive(Clone)]
struct Node {
    id: Id,
    alive: bool,
    folder: bool,
    name: Vec<u8>,
    /// Number of the folder in `nodes`. 0 is the top folder and 1 the bin.
    parent: usize,
    data: Vec<u8>,
    owner: Who,
    mode: u32,
    old_parent: usize,
    deleted_by: u32,
}

type Answer<T> = Result<T, Error>;

impl Node {
    fn new(folder: bool, name: &[u8], parent: usize, owner: Who, mode: u32) -> Node {
        Node {
            id: Id::NONE,
            alive: true,
            folder,
            name: name.to_vec(),
            parent,
            data: vec![],
            owner,
            mode,
            old_parent: 0,
            deleted_by: 0,
        }
    }
}

impl Model {
    /// The model and the real thing, both empty and with everybody let in.
    fn start(files: &mut Files) -> Model {
        files.start(NOW);
        files.set_mode(ROOT, Id::TOP, 0o777).unwrap();
        let mut top = Node::new(true, b"", 0, ROOT, 0o777);
        top.id = Id::TOP;
        Model { nodes: vec![top, Node::new(true, b"", 1, ROOT, 0o700)] }
    }

    fn may(&self, who: Who, at: usize, want: u32) -> bool {
        let node = &self.nodes[at];
        let shift = if who.user == 0 {
            return true;
        } else if who.user == node.owner.user {
            6
        } else if who.group == node.owner.group {
            3
        } else {
            0
        };
        node.mode >> shift & want == want
    }

    /// The numbers of everything above, from the node itself up to the top or the bin.
    fn line_up(&self, at: usize) -> Vec<usize> {
        let mut all = vec![at];
        while *all.last().unwrap() > 1 {
            all.push(self.nodes[*all.last().unwrap()].parent);
        }
        all
    }

    fn live(&self, at: usize) -> bool {
        self.line_up(at).last() == Some(&0)
    }

    fn path(&self, at: usize) -> Vec<u8> {
        let mut names: Vec<_> = self.line_up(at).iter().map(|&i| &self.nodes[i].name[..]).collect();
        names.reverse();
        names.join(&b'/')
    }

    fn child(&self, folder: usize, name: &[u8]) -> Option<usize> {
        let wanted = Self::real_name(folder, name);
        (2..self.nodes.len()).find(|&i| {
            let node = &self.nodes[i];
            node.alive && node.parent == folder && node.name.eq_ignore_ascii_case(&wanted)
        })
    }

    /// The folder, what is there already, and the last name.
    fn locate(&self, who: Who, path: &str) -> Answer<(usize, Option<usize>, Vec<u8>)> {
        if path.starts_with("\\\\") {
            return Err(Error::NoNetwork);
        }
        let path = path.replace('\\', "/");
        let path = path.strip_prefix("C:").unwrap_or(&path);
        let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        let mut here = 0;
        for (i, &part) in parts.iter().enumerate() {
            if !self.nodes[here].folder {
                return Err(Error::NotFolder);
            }
            if !self.may(who, here, 1) {
                return Err(Error::NotAllowed);
            }
            let found = match part {
                "." => Some(here),
                ".." => Some(self.nodes[here].parent),
                _ => self.child(here, part.as_bytes()),
            };
            if i + 1 == parts.len() && part != "." && part != ".." {
                if path.ends_with('/') && found.is_some_and(|at| !self.nodes[at].folder) {
                    return Err(Error::NotFolder);
                }
                return Ok((here, found, part.as_bytes().to_vec()));
            }
            here = found.ok_or(Error::NotFound)?;
        }
        Ok((here, Some(here), vec![]))
    }

    fn good_name(name: &[u8]) -> Answer<()> {
        if name.len() > 64 {
            return Err(Error::NameTooLong);
        }
        let text = std::str::from_utf8(name).map_err(|_| Error::BadName)?;
        let bad = |c: char| "/\\:*?\"<>|".contains(c) || (c as u32) < 32 || c as u32 == 127;
        if text.is_empty() || text.contains(bad) || text.ends_with(['.', ' ']) {
            return Err(Error::BadName);
        }
        Ok(())
    }

    fn real_name(folder: usize, name: &[u8]) -> Vec<u8> {
        let users = folder == 0 && name.eq_ignore_ascii_case(b"users");
        if users { b"home".to_vec() } else { name.to_vec() }
    }

    fn used_blocks(&self) -> usize {
        self.nodes.iter().filter(|n| n.alive).map(|n| n.data.len().div_ceil(BLOCK)).sum()
    }

    fn create(&mut self, who: Who, folder: usize, name: &[u8], is_folder: bool) -> Answer<usize> {
        if !self.nodes[folder].folder {
            return Err(Error::NotFolder);
        }
        Self::good_name(name)?;
        if !self.may(who, folder, 3) {
            return Err(Error::NotAllowed);
        }
        if self.child(folder, name).is_some() {
            return Err(Error::Exists);
        }
        let name = Self::real_name(folder, name);
        if self.path(folder).len() + 1 + name.len() > PATH_MAX {
            return Err(Error::PathTooLong);
        }
        if self.nodes.iter().filter(|n| n.alive).count() == ENTRIES {
            return Err(Error::TooManyFiles);
        }
        let mode = if is_folder { 0o755 } else { 0o644 };
        self.nodes.push(Node::new(is_folder, &name, folder, who, mode));
        Ok(self.nodes.len() - 1)
    }

    fn write(&mut self, who: Who, at: usize, offset: usize, data: &[u8]) -> Answer<()> {
        if self.nodes[at].folder {
            return Err(Error::IsFolder);
        }
        if !self.may(who, at, 2) {
            return Err(Error::NotAllowed);
        }
        let old = self.nodes[at].data.clone();
        if offset > old.len() {
            return Err(Error::BadOffset);
        }
        let mut new = old[..offset].to_vec();
        new.extend(data);
        new.extend(old.iter().skip(offset + data.len()));
        self.nodes[at].data = new;
        if self.used_blocks() > BLOCKS {
            self.nodes[at].data = old;
            return Err(Error::DiskFull);
        }
        Ok(())
    }

    fn takeable(&self, who: Who, at: usize) -> bool {
        if at < 2 {
            return false;
        }
        let (node, folder) = (&self.nodes[at], &self.nodes[self.nodes[at].parent]);
        let owners = [node.owner.user, folder.owner.user];
        who.user == 0
            || if node.parent == 1 {
                node.deleted_by == who.user
            } else {
                let own = folder.mode & 0o1000 == 0 || owners.contains(&who.user);
                self.may(who, node.parent, 3) && own
            }
    }

    fn remove(&mut self, who: Who, at: usize) -> Answer<()> {
        if !self.takeable(who, at) {
            return Err(Error::NotAllowed);
        }
        if self.nodes.iter().any(|n| n.alive && n.parent == at) {
            return Err(Error::NotEmpty);
        }
        self.forget(at);
        Ok(())
    }

    fn forget(&mut self, at: usize) {
        self.nodes[at].alive = false;
        self.nodes[at].data.clear();
    }

    fn place(&mut self, who: Who, at: usize, to: usize, name: &[u8], replace: bool) -> Answer<()> {
        if !self.nodes[to].folder {
            return Err(Error::NotFolder);
        }
        Self::good_name(name)?;
        if !self.takeable(who, at) || !self.may(who, to, 3) {
            return Err(Error::NotAllowed);
        }
        if self.line_up(to).contains(&at) {
            return Err(Error::IntoItself);
        }
        let (from, folder) = (self.nodes[at].parent, self.nodes[at].folder);
        if folder && from != to && from != 1 && !self.may(who, at, 2) {
            return Err(Error::NotAllowed);
        }
        let blocked = self.child(to, name).filter(|&other| other != at);
        if let Some(other) = blocked {
            if !replace {
                return Err(Error::Exists);
            }
            if self.nodes[other].folder {
                return Err(Error::IsFolder);
            }
            if folder {
                return Err(Error::NotFolder);
            }
            if !self.takeable(who, other) {
                return Err(Error::NotAllowed);
            }
        }
        // Try it, and look at all the paths that come out.
        let old = (from, self.nodes[at].name.clone());
        self.nodes[at].parent = to;
        self.nodes[at].name = Self::real_name(to, name);
        let moved =
            (2..self.nodes.len()).filter(|&i| self.nodes[i].alive && self.line_up(i).contains(&at));
        if moved.map(|i| self.path(i).len()).max() > Some(PATH_MAX) {
            (self.nodes[at].parent, self.nodes[at].name) = old;
            return Err(Error::PathTooLong);
        }
        if let Some(other) = blocked {
            self.forget(other);
        }
        Ok(())
    }

    fn recycle(&mut self, who: Who, at: usize) -> Answer<()> {
        if !self.takeable(who, at) || self.nodes[at].folder && !self.may(who, at, 2) {
            return Err(Error::NotAllowed);
        }
        let node = &mut self.nodes[at];
        node.old_parent = node.parent;
        node.parent = 1;
        node.deleted_by = who.user;
        Ok(())
    }

    fn restore(&mut self, who: Who, at: usize) -> Answer<()> {
        let folder = self.nodes[at].old_parent;
        if !self.nodes[folder].alive || !self.live(folder) {
            return Err(Error::OldFolderGone);
        }
        let name = self.nodes[at].name.clone();
        self.place(who, at, folder, &name, false)
    }

    /// Compares everything there is.
    fn compare(&self, files: &Files) {
        files.assert_sound();
        let alive = self.nodes.iter().filter(|n| n.alive).count();
        assert_eq!(files.usage().entries as usize, alive);
        assert_eq!(files.usage().blocks as usize, self.used_blocks());
        for (at, node) in self.nodes.iter().enumerate().skip(2) {
            if !node.alive {
                assert_eq!(files.info(node.id), Err(Error::Gone));
                continue;
            }
            let info = files.info(node.id).unwrap();
            assert_eq!(files.name(node.id), node.name);
            assert_eq!(info.kind == FOLDER, node.folder);
            assert_eq!(info.mode, node.mode);
            assert_eq!((info.owner, info.group), (node.owner.user, node.owner.group));
            if self.live(at) {
                assert_eq!(path(files, node.id, Style::Linux).as_bytes(), self.path(at));
            } else {
                assert!(files.path(node.id, Style::Linux, &mut Text::new()).is_err());
            }
            if !node.folder {
                assert_eq!(contents(files, node.id), node.data);
                continue;
            }
            let children = self.nodes.iter().filter(|n| n.alive && n.parent == at);
            let mut names: Vec<_> = children.map(|n| n.name.clone()).collect();
            names.sort_by_key(|name| name.to_ascii_lowercase());
            let mut listed = Vec::new();
            let mut child = files.first(ROOT, node.id).unwrap();
            while child.exists() {
                listed.push(files.name(child).to_vec());
                child = files.next(child).unwrap();
            }
            assert_eq!(listed, names);
        }
    }
}

fn random_path(random: &mut Random) -> String {
    let long = "n".repeat(64);
    let longer = "n".repeat(65);
    let names = [
        "a", "B", "home", "d.txt", &long, "A", "b", "Users", "\u{e9}", "a b", ".", "..", "x:y",
        "end.", &longer, "q*",
    ];
    let mut path = String::from(random.pick(&["/", "\\", "C:\\", "C:/", "//", "\\\\"]));
    for i in 0..=random.below(5) {
        if i > 0 {
            path += random.pick(&["/", "/", "\\", "//", "/./"]);
        }
        // Unusual names are rarer.
        let common = random.below(4) > 0;
        path += names[random.below(if common { 5 } else { names.len() })];
    }
    path += random.pick(&["", "", "", "", "", "", "/", "\\", "/."]);
    path
}

/// More than 1,000,000 random operations, with every answer checked.
#[test]
fn a_million_random_operations_match_the_model() {
    const THREADS: u64 = 20;
    in_parallel(THREADS, |seed| {
        let mut random = Random(seed);
        let mut files: Box<Files> = zeroed();
        let mut model = Model::start(&mut files);
        let mut worked = [0; 12];
        let mut refused = std::collections::BTreeMap::new();
        for step in 0..1_300_000 / THREADS {
            let who = [ROOT, ME, FRIEND, STRANGER, ME][random.below(5)];
            let mut text = random_path(&mut random);
            if random.below(4) > 0 {
                let there: Vec<usize> = (0..model.nodes.len())
                    .filter(|&i| model.nodes[i].alive && model.live(i))
                    .collect();
                let some = there[random.below(there.len())];
                // Something that exists, or something new right next to it.
                text = String::from_utf8(model.path(some)).unwrap() + &text;
                match random.below(6) {
                    0 => {}
                    1 => {
                        text.truncate(model.path(some).len());
                        text += random.pick(&["/a", "\\B", "/d.txt"]);
                    }
                    _ => text.truncate(model.path(some).len().max(1)),
                }
            }
            let action = random.below(12);
            let place = files.locate(who, Id::TOP, text.as_bytes());
            let expected = model.locate(who, &text);
            let context = format!("seed {seed} step {step} action {action} {text}");

            let (place, (folder, found, name)) = match (place, expected) {
                (Ok(place), Ok(expected)) => (place, expected),
                (real, right) => {
                    let error = right.unwrap_err();
                    assert_eq!(real.err(), Some(error), "{context}");
                    *refused.entry(error as u32).or_insert(0) += 1;
                    continue;
                }
            };
            assert_eq!(place.name(text.as_bytes()), name, "{context}");
            assert_eq!(place.folder, model.nodes[folder].id, "{context}");
            let found_id = found.map_or(Id::NONE, |at| model.nodes[at].id);
            assert_eq!(place.found, found_id, "{context}");

            let binned: Vec<usize> = (2..model.nodes.len())
                .filter(|&i| model.nodes[i].alive && model.nodes[i].parent == 1)
                .collect();
            let (at, id) = match action {
                // The bin has no path, so choose something in it.
                9 | 10 if binned.is_empty() => continue,
                9 | 10 => {
                    let at = binned[random.below(binned.len())];
                    (at, model.nodes[at].id)
                }
                0..=2 => (0, Id::NONE),
                _ if found.is_none() => continue,
                _ => (found.unwrap(), place.found),
            };
            let size = model.nodes[at].data.len();
            let is_folder = model.nodes[at].folder;
            let (real, right) = match action {
                0..=2 => {
                    let kind = if random.below(2) == 0 { FOLDER } else { FILE };
                    let real = files.create(who, place.folder, &name, kind);
                    let right = model.create(who, folder, &name, kind == FOLDER);
                    if let (Ok(id), Ok(at)) = (real, right) {
                        model.nodes[at].id = id;
                    }
                    (real.map(|_| ()), right.map(|_| ()))
                }
                4 if !is_folder && random.below(3) == 0 => {
                    // The copy shares its contents with the file, until something is
                    // written to one of them.
                    let name = format!("copy{}", random.below(30));
                    let folder = model.nodes[at].parent;
                    let to = model.nodes[folder].id;
                    let real = files.copy_tree(who, id, to, name.as_bytes());
                    let data = model.nodes[at].data.clone();
                    let full = model.used_blocks() + data.len().div_ceil(BLOCK) > BLOCKS;
                    let right = if !model.may(who, at, 4) {
                        Err(Error::NotAllowed)
                    } else if full {
                        Err(Error::DiskFull)
                    } else {
                        model.create(who, folder, name.as_bytes(), false)
                    };
                    if let (Ok(id), Ok(new)) = (real, right) {
                        let mode = model.nodes[at].mode;
                        let node = &mut model.nodes[new];
                        (node.id, node.data, node.mode) = (id, data, mode);
                    }
                    (real.map(|_| ()), right.map(|_| ()))
                }
                3 | 4 => {
                    let offset = [0, size, random.below(size + 2)][random.below(3)];
                    // Some big ones, to fill the disk.
                    let most = [6000, 1_000_000][random.below(2)];
                    let data = vec![random.next() as u8; random.below(most)];
                    (files.write(who, id, offset, &data), model.write(who, at, offset, &data))
                }
                5 => {
                    let offset = random.below(size + 2);
                    let mut out = vec![0; random.below(3000)];
                    let real = files.read(who, id, offset, &mut out);
                    let right = if is_folder {
                        Err(Error::IsFolder)
                    } else if !model.may(who, at, 4) {
                        Err(Error::NotAllowed)
                    } else {
                        let rest = model.nodes[at].data.get(offset..).unwrap_or(&[]);
                        let rest = &rest[..rest.len().min(out.len())];
                        assert_eq!(&out[..rest.len()], rest, "{context}");
                        Ok(rest.len())
                    };
                    assert_eq!(real, right, "{context}");
                    (real.map(|_| ()), right.map(|_| ()))
                }
                6 => (files.remove(who, id), model.remove(who, at)),
                7 => {
                    let mut other = random_path(&mut random);
                    // Try to put things inside themselves now and then.
                    if random.below(4) == 0 {
                        other = String::from_utf8(model.path(at)).unwrap() + "/a";
                    }
                    let to = files.locate(who, Id::TOP, other.as_bytes());
                    let expected = model.locate(who, &other);
                    let (Ok(to), Ok((folder, _, name))) = (to, expected) else { continue };
                    let replace = random.below(2) == 0;
                    let real = files.move_to(who, id, to.folder, &name, replace);
                    (real, model.place(who, at, folder, &name, replace))
                }
                8 => (files.recycle(who, id), model.recycle(who, at)),
                9 => (files.restore(who, id), model.restore(who, at)),
                10 if random.below(2) == 0 => (files.remove(who, id), model.remove(who, at)),
                10 => {
                    let real = files.restore_to(who, id, place.folder, &name);
                    (real, model.place(who, at, folder, &name, false))
                }
                _ if random.below(3) == 0 && at != 0 => {
                    // Mostly keep things usable for the owner.
                    let usable = if random.below(5) > 0 { 0o700 } else { 0 };
                    let mode = random.below(0o2000) as u32 | usable;
                    let owner = who.user == 0 || who.user == model.nodes[at].owner.user;
                    if owner {
                        model.nodes[at].mode = mode;
                    }
                    let right = if owner { Ok(()) } else { Err(Error::NotAllowed) };
                    (files.set_mode(who, id, mode), right)
                }
                _ => {
                    let cut = random.below(size + 2);
                    let right = if is_folder {
                        Err(Error::IsFolder)
                    } else if !model.may(who, at, 2) {
                        Err(Error::NotAllowed)
                    } else if cut > size {
                        Err(Error::BadOffset)
                    } else {
                        model.nodes[at].data.truncate(cut);
                        Ok(())
                    };
                    (files.cut_to(who, id, cut), right)
                }
            };
            assert_eq!(real, right, "{context}");
            match right {
                Ok(()) => worked[action] += 1,
                Err(error) => *refused.entry(error as u32).or_insert(0) += 1,
            }
            if step % 500 == 0 {
                model.compare(&files);
                // Start again now and then. Otherwise the bin and the disk fill up, and
                // most things fail.
                if step % 2500 == 0 {
                    model = Model::start(&mut files);
                }
            }
        }
        model.compare(&files);
        // A test in which nothing works, or nothing fails, would prove nothing.
        assert!(worked.iter().all(|&count| count > 100), "seed {seed}: {worked:?} {refused:?}");
        for error in [
            Error::NotFound,
            Error::NotFolder,
            Error::IsFolder,
            Error::Exists,
            Error::NotAllowed,
            Error::BadName,
            Error::NameTooLong,
            Error::DiskFull,
            Error::NotEmpty,
            Error::IntoItself,
            Error::OldFolderGone,
            Error::BadOffset,
        ] {
            assert!(refused.contains_key(&(error as u32)), "seed {seed} never saw {error:?}");
        }
    });
}

/// Everything below a folder, with its contents, for comparing two of them.
fn tree(files: &Files, top: Id) -> Vec<(String, Vec<u8>, u32)> {
    let mut all = Vec::new();
    let mut at = files.walk(ROOT, top, top, true).unwrap();
    while at.exists() {
        let mut path = Text::<512>::new();
        files.path_below(top, at, b'/', &mut path).unwrap();
        let path = String::from_utf8(path.bytes().to_vec()).unwrap();
        let info = files.info(at).unwrap();
        all.push((path, if info.kind == FILE { contents(files, at) } else { vec![] }, info.mode));
        at = files.walk(ROOT, top, at, true).unwrap();
    }
    all
}

#[test]
fn whole_folders_are_copied_and_deleted() {
    let mut files: Box<Files> = zeroed();
    files.start(NOW);
    let home = files.add_home(ME, b"me").unwrap();
    let mut random = Random(5);
    let top = files.create(ME, home, b"top", FOLDER).unwrap();
    let mut folders = vec![top];
    for i in 0..60 {
        let parent = folders[random.below(folders.len())];
        let name = format!("n{i}");
        if random.below(3) == 0 {
            folders.push(files.create(ME, parent, name.as_bytes(), FOLDER).unwrap());
        } else {
            let id = files.create(ME, parent, name.as_bytes(), FILE).unwrap();
            let data: Vec<u8> = (0..random.below(2500)).map(|_| random.next() as u8).collect();
            files.write(ME, id, 0, &data).unwrap();
            files.set_mode(ME, id, 0o600 + random.below(0o100) as u32).unwrap();
        }
    }
    let before = tree(&files, top);
    assert_eq!(before.len(), 60);
    let changes = files.changes;
    let copy = files.copy_tree(ME, top, home, b"copy").unwrap();
    assert!(files.changes > changes);
    files.assert_sound();
    assert_eq!(tree(&files, copy), before);
    assert_eq!(tree(&files, top), before);

    // A folder cannot go into itself, or over something that is there.
    assert_eq!(files.copy_tree(ME, top, *folders.last().unwrap(), b"x"), Err(Error::IntoItself));
    assert_eq!(files.copy_tree(ME, top, home, b"copy"), Err(Error::Exists));
    assert_eq!(files.copy_tree(STRANGER, top, home, b"y"), Err(Error::NotAllowed));
    // The next ones do not fit. What was there stays, and nothing half done is left.
    let mut made = 0;
    let error = loop {
        let usage = files.usage();
        match files.copy_tree(ME, top, home, format!("more{made}").as_bytes()) {
            Ok(_) => made += 1,
            Err(error) => {
                assert_eq!(files.usage(), usage);
                break error;
            }
        }
    };
    assert!(made < 4 && matches!(error, Error::DiskFull | Error::TooManyFiles), "{error:?}");
    files.assert_sound();
    assert_eq!(tree(&files, copy), before);

    let used = files.usage().entries;
    assert_eq!(files.remove_tree(STRANGER, copy), Err(Error::NotAllowed));
    files.remove_tree(ME, copy).unwrap();
    assert_eq!((files.usage().entries, files.is_there(copy)), (used - 61, false));
    assert_eq!(files.remove_tree(ME, copy), Err(Error::Gone));
    files.assert_sound();
    // It also works on things in the bin.
    files.recycle(ME, top).unwrap();
    files.remove_tree(ME, top).unwrap();
    assert!(!files.first_in_bin(ME).exists());
    files.assert_sound();
}

#[test]
fn every_kind_of_change_is_counted() {
    let mut files: Box<Files> = zeroed();
    files.start(NOW);
    let home = files.add_home(ME, b"me").unwrap();
    let mut last = files.changes;
    let mut counted = |files: &Files, what: &str| {
        assert!(files.changes > last, "{what}");
        last = files.changes;
    };
    let id = files.create(ME, home, b"a", FILE).unwrap();
    counted(&files, "create");
    files.write(ME, id, 0, b"hello").unwrap();
    counted(&files, "write");
    files.cut_to(ME, id, 1).unwrap();
    counted(&files, "cut_to");
    files.set_mode(ME, id, 0o600).unwrap();
    counted(&files, "set_mode");
    files.set_owner(ROOT, id, ME).unwrap();
    counted(&files, "set_owner");
    files.touch(ME, id).unwrap();
    counted(&files, "touch");
    files.move_to(ME, id, home, b"b", false).unwrap();
    counted(&files, "move_to");
    files.recycle(ME, id).unwrap();
    counted(&files, "recycle");
    files.restore(ME, id).unwrap();
    counted(&files, "restore");
    files.remove(ME, id).unwrap();
    counted(&files, "remove");
}

/// A copy takes no new contents, and still the two files part as soon as one is changed.
#[test]
fn copies_share_their_contents_until_they_change() {
    let mut files = new_files();
    let home = find(&files, "/home/me").unwrap();
    let first = files.create(ME, home, b"first", FILE).unwrap();
    let text: Vec<u8> = (0..BLOCK * 3 + 100).map(|i| (i / 7) as u8).collect();
    files.write(ME, first, 0, &text).unwrap();
    let second = files.copy_tree(ME, first, home, b"second").unwrap();
    let mut places = [[0u16; 8]; 2];
    assert_eq!(files.places(ME, first, READ, &mut places[0]), Ok(4));
    assert_eq!(files.places(ME, second, READ, &mut places[1]), Ok(4));
    assert_eq!(places[0], places[1]);
    // It counts in full, so that there is room for both to change.
    assert_eq!(files.usage().blocks, 8);
    files.write(ME, second, BLOCK + 5, b"other").unwrap();
    assert_eq!(contents(&files, first), text);
    let mut other = text.clone();
    other[BLOCK + 5..BLOCK + 10].copy_from_slice(b"other");
    assert_eq!(contents(&files, second), other);
    files.places(ME, second, READ, &mut places[1]).unwrap();
    assert_ne!(places[0][1], places[1][1]);
    assert_eq!(places[0][2], places[1][2]);
    files.assert_sound();
    files.remove(ME, first).unwrap();
    assert_eq!(contents(&files, second), other);
    files.assert_sound();
}

#[test]
fn places_for_writing_belong_to_one_file_only() {
    let mut files = new_files();
    let home = find(&files, "/home/me").unwrap();
    let first = files.create(ME, home, b"first", FILE).unwrap();
    files.write(ME, first, 0, &[1; BLOCK + 1]).unwrap();
    let second = files.copy_tree(ME, first, home, b"second").unwrap();
    files.set_size(ME, second, 2 * BLOCK).unwrap();
    let mut places = [0u16; 2];
    assert_eq!(files.places(ME, second, READ | WRITE, &mut places), Ok(2));
    files.free_places(|place| assert!(!places.contains(&place)));
    for place in places {
        files.contents_mut(place).fill(9);
    }
    assert_eq!(contents(&files, second), vec![9; 2 * BLOCK]);
    assert_eq!(contents(&files, first), vec![1; BLOCK + 1]);
    // The same rules as for any other change.
    assert_eq!(files.places(STRANGER, second, WRITE, &mut places), Err(Error::NotAllowed));
    assert_eq!(files.set_size(STRANGER, second, 1), Err(Error::NotAllowed));
    assert_eq!(files.set_size(ME, second, BLOCK * BLOCKS + 1), Err(Error::DiskFull));
    assert_eq!(files.places(ME, home, READ, &mut places), Err(Error::IsFolder));
    files.assert_sound();
}

#[test]
fn a_closed_folder_hides_all_that_is_below_it() {
    let mut files = new_files();
    let home = find(&files, "/home/me").unwrap();
    let open = files.create(ME, home, b"open", FOLDER).unwrap();
    let file = files.create(ME, open, b"file.txt", FILE).unwrap();
    files.set_mode(ME, home, 0o700).unwrap();
    assert!(files.can_reach(ME, file) && files.can_reach(ROOT, file));
    assert!(!files.can_reach(STRANGER, file) && !files.can_reach(STRANGER, open));
    assert!(files.can_reach(STRANGER, home) && files.can_reach(STRANGER, Id::TOP));
    files.set_mode(ME, home, 0o711).unwrap();
    assert!(files.can_reach(STRANGER, file));
    // Nothing leads to the bin, for nobody.
    files.recycle(ME, file).unwrap();
    assert!(!files.can_reach(ME, file) && !files.can_reach(ROOT, file));
    assert!(!files.can_reach(ME, Id::NONE));
}
