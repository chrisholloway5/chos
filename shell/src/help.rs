//! The commands there are: their names, their options and their help.

use crate::text::Text;

/// The longest name of a command.
pub const LONGEST: usize = 16;

/// Packs a name of up to 16 letters into two numbers, so names are quick to compare.
pub const fn pack(name: &[u8]) -> [u64; 2] {
    let mut packed = [0; 2];
    if name.len() > LONGEST {
        return packed;
    }
    let mut i = 0;
    while i < name.len() {
        packed[i / 8] |= (crate::text::lower(name[i]) as u64) << (8 * (i % 8));
        i += 1;
    }
    packed
}

pub const UNKNOWN: u32 = 0;
/// `NAME=value`
pub const ASSIGN: u32 = 1;
pub const LS: u32 = 2;
pub const DIR: u32 = 3;
pub const CD: u32 = 4;
pub const PWD: u32 = 5;
pub const CAT: u32 = 6;
pub const ECHO: u32 = 7;
pub const MKDIR: u32 = 8;
pub const RM: u32 = 9;
pub const RMDIR: u32 = 10;
pub const CP: u32 = 11;
pub const MV: u32 = 12;
pub const REN: u32 = 13;
pub const TOUCH: u32 = 14;
pub const FIND: u32 = 15;
pub const GREP: u32 = 16;
pub const HEAD: u32 = 17;
pub const TAIL: u32 = 18;
pub const WC: u32 = 19;
pub const SORT: u32 = 20;
pub const CLEAR: u32 = 21;
pub const DATE: u32 = 22;
pub const UNAME: u32 = 23;
pub const VER: u32 = 24;
pub const WHOAMI: u32 = 25;
pub const CHMOD: u32 = 26;
pub const PS: u32 = 27;
pub const KILL: u32 = 28;
pub const FREE: u32 = 29;
pub const DF: u32 = 30;
pub const HISTORY: u32 = 31;
pub const HELP: u32 = 32;
pub const SET: u32 = 33;
pub const UNSET: u32 = 34;
pub const TRASH: u32 = 35;
pub const RESTORE: u32 = 36;
pub const EXIT: u32 = 37;
pub const TRUE: u32 = 38;
pub const FALSE: u32 = 39;
pub const OPEN: u32 = 40;
pub const DESCRIBE: u32 = 41;
pub const NOTIFY: u32 = 42;
pub const ZIP: u32 = 43;
pub const UNZIP: u32 = 44;
pub const TAR: u32 = 45;
// The desktop does these, see `request.rs`.
pub const SYSTEMCTL: u32 = 46;
pub const JOURNAL: u32 = 47;
pub const SC: u32 = 48;
pub const NET: u32 = 49;
pub const SCHTASKS: u32 = 50;
pub const CRONTAB: u32 = 51;
pub const SHUTDOWN: u32 = 52;
pub const ID: u32 = 53;
pub const USERADD: u32 = 54;
pub const GROUPADD: u32 = 55;
pub const USERMOD: u32 = 56;
pub const CHOWN: u32 = 57;
pub const STARTUP: u32 = 58;

/// True if the desktop has to do this command. It then gets the line as it is.
pub const fn asks(command: u32) -> bool {
    command >= SYSTEMCTL && command <= STARTUP
}
pub const FIREWALL: u32 = 59;
pub const UFW: u32 = 60;

/// A name that can be typed.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Name {
    pub packed: [u64; 2],
    pub command: u32,
    /// 1 for the Windows name, which takes options such as `/s`.
    pub windows: u32,
}

impl Name {
    pub fn write(&self, out: &mut Text<LONGEST>) {
        out.clear();
        let mut i = 0;
        while i < LONGEST {
            let letter = (self.packed[i / 8] >> (8 * (i % 8))) as u8;
            if letter == 0 {
                return;
            }
            out.push(letter);
            i += 1;
        }
    }
}

const fn linux(name: &[u8], command: u32) -> Name {
    Name { packed: pack(name), command, windows: 0 }
}

const fn windows(name: &[u8], command: u32) -> Name {
    Name { packed: pack(name), command, windows: 1 }
}

pub const NAMES: usize = 86;

/// Every name, in alphabetical order for Tab completion.
static TABLE: [Name; NAMES] = [
    linux(b"cat", CAT),
    linux(b"cd", CD),
    windows(b"chdir", CD),
    linux(b"chgrp", CHOWN),
    linux(b"chmod", CHMOD),
    linux(b"chown", CHOWN),
    linux(b"clear", CLEAR),
    windows(b"cls", CLEAR),
    windows(b"copy", CP),
    linux(b"cp", CP),
    linux(b"crontab", CRONTAB),
    linux(b"date", DATE),
    windows(b"del", RM),
    linux(b"df", DF),
    linux(b"describe", DESCRIBE),
    windows(b"dir", DIR),
    linux(b"echo", ECHO),
    linux(b"env", SET),
    windows(b"erase", RM),
    linux(b"exit", EXIT),
    linux(b"export", SET),
    linux(b"false", FALSE),
    linux(b"find", FIND),
    windows(b"findstr", GREP),
    linux(b"firewall", FIREWALL),
    linux(b"free", FREE),
    linux(b"gpasswd", USERMOD),
    linux(b"grep", GREP),
    linux(b"groupadd", GROUPADD),
    linux(b"groupdel", GROUPADD),
    linux(b"groups", ID),
    linux(b"head", HEAD),
    linux(b"help", HELP),
    linux(b"history", HISTORY),
    linux(b"id", ID),
    linux(b"journalctl", JOURNAL),
    linux(b"kill", KILL),
    linux(b"ls", LS),
    linux(b"man", HELP),
    windows(b"md", MKDIR),
    linux(b"mkdir", MKDIR),
    windows(b"move", MV),
    linux(b"mv", MV),
    windows(b"net", NET),
    linux(b"notify", NOTIFY),
    linux(b"open", OPEN),
    linux(b"poweroff", SHUTDOWN),
    linux(b"ps", PS),
    linux(b"pwd", PWD),
    windows(b"rd", RMDIR),
    linux(b"reboot", SHUTDOWN),
    windows(b"ren", REN),
    windows(b"rename", REN),
    linux(b"restore", RESTORE),
    linux(b"rm", RM),
    linux(b"rmdir", RMDIR),
    windows(b"sc", SC),
    windows(b"schtasks", SCHTASKS),
    windows(b"set", SET),
    linux(b"shutdown", SHUTDOWN),
    linux(b"sort", SORT),
    windows(b"start", OPEN),
    linux(b"startup", STARTUP),
    linux(b"systemctl", SYSTEMCTL),
    linux(b"tail", TAIL),
    linux(b"tar", TAR),
    windows(b"taskkill", KILL),
    windows(b"tasklist", PS),
    linux(b"touch", TOUCH),
    linux(b"trash", TRASH),
    linux(b"true", TRUE),
    windows(b"type", CAT),
    linux(b"ufw", UFW),
    linux(b"uname", UNAME),
    linux(b"unset", UNSET),
    linux(b"unzip", UNZIP),
    linux(b"useradd", USERADD),
    linux(b"userdel", USERADD),
    linux(b"usermod", USERMOD),
    windows(b"ver", VER),
    linux(b"wc", WC),
    linux(b"whoami", WHOAMI),
    linux(b"zip", ZIP),
    // Not in the list above because Tab has better things to offer.
    linux(b"logout", EXIT),
    linux(b"quit", EXIT),
    linux(b"printenv", SET),
];

pub fn name(index: usize) -> Name {
    TABLE[index]
}

/// Finds what a typed word means. The command is [`UNKNOWN`] if there is none.
pub fn find(word: &[u8]) -> Name {
    let packed = pack(word);
    let mut i = 0;
    while i < NAMES {
        let name = TABLE[i].packed;
        if packed[0] != 0 && name[0] == packed[0] && name[1] == packed[1] {
            return TABLE[i];
        }
        i += 1;
    }
    Name { packed: [0; 2], command: UNKNOWN, windows: 0 }
}

/// A set of letters, with `a` as bit 0.
pub const fn letters(text: &[u8]) -> u32 {
    let mut set = 0;
    let mut i = 0;
    while i < text.len() {
        set |= 1 << (crate::text::lower(text[i]) - b'a');
        i += 1;
    }
    set
}

/// Bits after the letters, for options that are not a letter.
pub const DIGIT_ONE: u32 = 1 << 26;
pub const NEEDS_FOLDERS: u32 = 1 << 27;
pub const NEEDS_FILES: u32 = 1 << 28;

/// The options of a command that follow a `-`.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Options {
    pub small: u32,
    pub big: u32,
    /// Small letters that are followed by a number.
    pub number: u32,
}

const fn options(small: &[u8], big: &[u8], number: &[u8]) -> Options {
    Options { small: letters(small), big: letters(big), number: letters(number) }
}

pub fn dash_options(command: u32) -> Options {
    match command {
        LS => options(b"adhlrtf", b"AFRS", b""),
        PWD => options(b"", b"W", b""),
        CAT => options(b"n", b"", b""),
        MKDIR => options(b"p", b"", b""),
        RM => options(b"fr", b"R", b""),
        CP => options(b"fnrv", b"R", b""),
        MV => options(b"fnv", b"", b""),
        GREP => options(b"cilnqrvh", b"EFRH", b""),
        HEAD => options(b"", b"", b"nc"),
        TAIL => options(b"", b"", b"nc"),
        WC => options(b"lwc", b"", b""),
        SORT => options(b"fnru", b"", b""),
        DATE => options(b"u", b"", b""),
        UNAME => options(b"amnrsv", b"", b""),
        CHMOD => options(b"", b"R", b""),
        PS => options(b"aefux", b"A", b""),
        FREE => options(b"hkm", b"", b""),
        DF => options(b"hk", b"", b""),
        HISTORY => options(b"c", b"", b""),
        TRASH => options(b"e", b"", b""),
        ZIP => options(b"qrv", b"", b""),
        UNZIP => options(b"lnoqv", b"", b""),
        TAR => options(b"ckptvxz", b"", b""),
        _ => options(b"", b"", b""),
    }
}

/// True for options that are followed by a name, such as `tar -f work.tar`.
pub fn takes_name(command: u32, letter: u8) -> bool {
    command == TAR && (letter == b'f' || letter == b'C') || command == UNZIP && letter == b'd'
}

/// What an option such as `/s` means for a command, as the letters of the matching `-`
/// options. 0 if the command does not have it. `text` is what follows the `/`.
pub fn slash_option(command: u32, windows: bool, text: &[u8]) -> u32 {
    let is = |option: &[u8]| crate::text::same_word(text, option);
    match command {
        DIR if is(b"a") => letters(b"a"),
        DIR if is(b"ad") || is(b"a:d") => letters(b"a") | NEEDS_FOLDERS,
        DIR if is(b"a-d") || is(b"a:-d") => letters(b"a") | NEEDS_FILES,
        DIR if is(b"b") => letters(b"b"),
        DIR if is(b"s") => letters(b"s"),
        DIR if is(b"w") => letters(b"w"),
        DIR if is(b"o") || is(b"on") || is(b"o:n") => letters(b"n"),
        DIR if is(b"o-n") || is(b"o:-n") => letters(b"r"),
        // Windows puts the smallest and the oldest first.
        DIR if is(b"os") || is(b"o:s") => letters(b"zr"),
        DIR if is(b"o-s") || is(b"o:-s") => letters(b"z"),
        DIR if is(b"od") || is(b"o:d") => letters(b"tr"),
        DIR if is(b"o-d") || is(b"o:-d") => letters(b"t"),
        CD if is(b"d") => letters(b"d"),
        RM if windows && (is(b"q") || is(b"f")) => letters(b"f"),
        RMDIR if windows && is(b"s") => letters(b"r"),
        RMDIR if windows && is(b"q") => letters(b"q"),
        CP | MV if windows && is(b"y") => letters(b"y"),
        GREP if windows && is(b"i") => letters(b"i"),
        GREP if windows && is(b"n") => letters(b"n"),
        GREP if windows && is(b"v") => letters(b"v"),
        GREP if windows && is(b"s") => letters(b"r"),
        GREP if windows && is(b"m") => letters(b"l"),
        GREP if windows && is(b"r") => letters(b"e"),
        GREP if windows && is(b"l") => letters(b"f"),
        // `find "text" file` on Windows searches inside files.
        FIND if is(b"i") => letters(b"i"),
        FIND if is(b"n") => letters(b"n"),
        FIND if is(b"v") => letters(b"v"),
        FIND if is(b"c") => letters(b"c"),
        SORT if is(b"r") => letters(b"r"),
        DATE if is(b"t") => letters(b"t"),
        KILL if windows && is(b"pid") => letters(b"p"),
        KILL if windows && is(b"im") => letters(b"m"),
        KILL if windows && is(b"f") => letters(b"f"),
        _ => 0,
    }
}

/// How many names a command needs at least.
pub fn least_names(command: u32) -> u32 {
    match command {
        MKDIR | RM | RMDIR | TOUCH | GREP | KILL | UNSET | RESTORE | NOTIFY | UNZIP => 1,
        CP | MV | REN | CHMOD | ZIP => 2,
        _ => 0,
    }
}

/// The lines that `help` shows.
pub const LIST_LINES: usize = 42;

pub fn list_line(line: usize) -> &'static [u8] {
    match line {
        0 => b"Both Linux and Windows names work. For more about one, type: help NAME\n\n",
        1 => b"  ls, dir              List a folder\n",
        2 => b"  cd, pwd              Go to a folder, show where you are\n",
        3 => b"  cat, type            Show what is in a file\n",
        4 => b"  echo                 Show some text\n",
        5 => b"  mkdir, md            Make a folder\n",
        6 => b"  touch                Make an empty file\n",
        7 => b"  cp, copy             Copy files and folders\n",
        8 => b"  mv, move, ren        Move or rename\n",
        9 => b"  rm, del, rmdir, rd   Delete for good\n",
        10 => b"  trash, restore       Use the Recycle Bin\n",
        11 => b"  open, start          Open a file or folder in a window\n",
        12 => b"  zip, unzip, tar      Pack files together, unpack them\n",
        13 => b"  describe, notify     Put the screen in words, show a notification\n",
        14 => b"  find                 Find files by name\n",
        15 => b"  grep, findstr        Find text in files\n",
        16 => b"  head, tail           Show the first or last lines\n",
        17 => b"  sort, wc             Sort lines, count lines and words\n",
        18 => b"  chmod                Change permissions\n",
        19 => b"  ps, tasklist         List running programs\n",
        20 => b"  kill, taskkill       End a program\n",
        21 => b"  free, df             Show free memory and free disk space\n",
        22 => b"  date, whoami         Show the date, show your name\n",
        23 => b"  uname, ver           Show the version of the system\n",
        24 => b"  firewall, ufw        See and change the firewall\n",
        25 => b"  set, export, unset   Change variables\n",
        26 => b"  history              List the commands you typed\n",
        27 => b"  clear, cls           Clear the screen\n",
        28 => b"  exit                 Close the command line\n",
        29 => b"  systemctl, sc, net   See, start and stop services\n",
        30 => b"  journalctl           Show the system log\n",
        31 => b"  schtasks, crontab    Run commands at set times\n",
        32 => b"  startup              Choose what opens when chos starts\n",
        33 => b"  useradd, usermod, id Manage accounts and groups\n",
        34 => b"  chown, chgrp         Change who a file belongs to\n",
        35 => b"  shutdown, reboot     Turn off, or start chos again\n",
        36 => b"\nJoining commands:\n",
        37 => b"  a | b        give the output of a to b\n",
        38 => b"  a > file     write the output to a file (>> adds to the end, < reads)\n",
        39 => b"  a && b       run b if a worked (|| if it did not, ; always)\n",
        40 => b"  *.txt        all names that fit (? is one letter)\n",
        _ => b"  $HOME        the value of a variable (%HOME% is the same)\n",
    }
}

/// How to use one command.
pub fn usage(command: u32) -> &'static [u8] {
    match command {
        LS => {
            b"ls [-l] [-a] [-h] [-t] [-S] [-r] [-R] [-d] [-1] [-F] [name ...]\n\
List what is in a folder.\n\
  -l  one per line, with permissions, owner, size and time\n\
  -a  also names that start with a dot     -h  sizes such as 12K\n\
  -t  newest first    -S  largest first    -r  the other way round\n\
  -R  folders inside too    -d  the folder itself    -1  one name per line\n"
        }
        DIR => {
            b"dir [/a] [/ad] [/a-d] [/b] [/s] [/w] [/on] [/os] [/od] [name ...]\n\
List what is in a folder. The name can have * and ? in it.\n\
  /a  also names that start with a dot    /ad  only folders    /a-d  only files\n\
  /b  names only    /s  folders inside too    /w  several in a row\n\
  /on /os /od  sort by name, size or date (/o-d the other way round)\n"
        }
        CD => {
            b"cd [folder]\n\
Go to a folder. Without a name, go to your home folder.\n\
  cd ..  one folder up    cd -  back to where you were\n"
        }
        PWD => b"pwd [-W]\nShow the folder you are in. -W writes it the Windows way.\n",
        CAT => b"cat [-n] [file ...]\nShow what is in files. -n numbers the lines.\n",
        ECHO => b"echo [-n] [text ...]\nShow some text. -n stays on the same line.\n",
        MKDIR => {
            b"mkdir [-p] folder ...\n\
Make folders. -p also makes the folders on the way there. md always does.\n"
        }
        RM => {
            b"rm [-r] [-f] name ...    del [/q] [/f] name ...\n\
Delete for good. The Recycle Bin is not used: see trash.\n\
  -r  folders with everything in them    -f  no message if it does not exist\n"
        }
        RMDIR => {
            b"rmdir folder ...    rd [/s] [/q] folder ...\n\
Delete empty folders. /s deletes everything in them too, for good.\n"
        }
        CP => {
            b"cp [-r] [-n] [-v] from ... to    copy [/y] from ... to\n\
Copy files. cp replaces files that are there. copy only does that with /y.\n\
  -r  folders with everything in them    -n  never replace    -v  show each one\n"
        }
        MV => {
            b"mv [-n] [-v] from ... to    move [/y] from ... to\n\
Move or rename. mv replaces files that are there. move only does that with /y.\n\
  -n  never replace    -v  show each one\n"
        }
        REN => {
            b"ren name newname    ren *.txt *.bak\n\
Give a file or folder another name. It stays in the same folder.\n"
        }
        TOUCH => b"touch file ...\nSet the time of files to now. Makes them if they are missing.\n",
        FIND => {
            b"find [folder ...] [-name WORD] [-iname WORD] [-type f|d] [-maxdepth N]\n\
List everything in a folder and the folders inside it.\n\
  -name  only names that fit, such as *.txt    -iname  the same, A or a\n\
  -type  f for files, d for folders    -maxdepth  how many folders deep\n\
find [/i] [/n] [/v] [/c] \"text\" [file ...]\n\
The Windows way: find text in files.\n"
        }
        GREP => {
            b"grep [-i] [-n] [-v] [-c] [-l] [-q] [-r] [-E] [-F] text [file ...]\n\
findstr [/i] [/n] [/v] [/m] [/s] [/l] [/c:\"text\"] text [file ...]\n\
Show the lines that contain some text.\n\
  -i  A is the same as a    -n  show line numbers    -v  lines without it\n\
  -c  only count    -l  only file names    -q  show nothing    -r  whole folders\n\
In the text, . is any letter, * repeats, ^ and $ are the start and end of a line,\n\
and [abc] is one of these. -E adds + ? and |. -F takes everything as it is.\n\
findstr looks for each word by itself, unless you use /c.\n"
        }
        HEAD => b"head [-n N] [-c N] [file ...]\nShow the first 10 lines, or N lines or bytes.\n",
        TAIL => {
            b"tail [-n N] [-n +N] [-c N] [file ...]\n\
Show the last 10 lines, or N lines or bytes. +N starts at line N.\n"
        }
        WC => b"wc [-l] [-w] [-c] [file ...]\nCount lines, words and bytes.\n",
        SORT => {
            b"sort [-r] [-n] [-u] [-f] [file ...]\n\
Sort lines. Capitals come before small letters.\n\
  -r  backwards    -n  by number    -u  leave out repeats    -f  A is the same as a\n"
        }
        CLEAR => b"clear\nClear the screen. Ctrl+L does the same.\n",
        DATE => {
            b"date [-u] [+FORMAT]    date /t\n\
Show the date and time. -u uses UTC. For example: date +%Y-%m-%d\n"
        }
        UNAME => b"uname [-a] [-s] [-n] [-r] [-m]\nShow the name and version of the system.\n",
        VER => b"ver\nShow the version of the system.\n",
        WHOAMI => b"whoami\nShow your name.\n",
        CHMOD => {
            b"chmod [-R] MODE name ...\n\
Change who can read (r), write (w) and open (x).\n\
  chmod 640 file    chmod u+w file    chmod go-rwx file    -R  whole folders\n"
        }
        PS => {
            b"ps [-e]    tasklist\nList your running programs. -e and tasklist show everyone's.\n"
        }
        KILL => {
            b"kill [-9] NUMBER ...    taskkill [/f] /pid NUMBER    taskkill [/f] /im NAME\n\
Ask a program to close. -9 and /f stop it at once, and unsaved work is lost.\n"
        }
        OPEN => {
            b"open [name]    start [name]\n\
Open a file or folder in a window. Without a name, open this folder.\n"
        }
        DESCRIBE => {
            b"describe\n\
Show everything on the screen in words: what it is, its name and how it is set.\n"
        }
        NOTIFY => b"notify text ...\nShow a notification. It stays in the list behind the clock.\n",
        FIREWALL | UFW => {
            b"firewall [on|off|rules|log]\n\
firewall allow|block [out|in] [PROGRAM] [ADDRESS] [tcp|udp|ping] [PORT] [for MINUTES]\n\
firewall remove NUMBER    firewall network public|private    firewall default ask|allow\n\
firewall try PROGRAM ADDRESS PORT    firewall practise PROGRAM ADDRESS PORT\n\
See and change the firewall. Without anything, show how it is set.\n\
  ADDRESS  203.0.113.80, 203.0.113.0/24, 2001:db8::80, or local for this network\n\
  PORT     80, 80-90 or 22/tcp    PROGRAM  files, terminal, task-manager and so on\n\
  try      ask whether this would be allowed    practise  act as if it happened\n\
Security asks you before it does anything that lets more through. ufw allow, deny,\n\
delete, status, enable and disable work too. With ufw, a rule is about coming in.\n"
        }
        FREE => b"free [-h] [-m]\nShow how much memory is in use, in KiB. -m uses MiB.\n",
        DF => b"df [-h]\nShow how full the drive is, in KiB.\n",
        HISTORY => b"history [-c]\nList the commands you typed. -c forgets them.\n",
        HELP => b"help [NAME]\nList the commands, or explain one.\n",
        SET | ASSIGN => {
            b"set NAME=value    export NAME=value    NAME=value\n\
Change a variable. Use it as $NAME or %NAME%. Without a name, list them all.\n"
        }
        ZIP => {
            b"zip [-q] file.zip name ...\n\
Pack files and folders into a new ZIP file. Folders go in with everything in them.\n\
  -q  do not show the names    -r  allowed, but folders are always packed whole\n"
        }
        UNZIP => {
            b"unzip [-l] [-o] [-q] file.zip [name ...] [-d folder]\n\
Unpack a ZIP file, or only some names from it. It can open tar files too.\n\
  -l  only list what is in it    -o  replace files that are there\n\
  -d  the folder to unpack to    -q  do not show the names\n"
        }
        TAR => {
            b"tar -c [-z] [-v] -f file.tar [-C folder] name ...\n\
tar -x [-k] [-v] -f file.tar [-C folder] [name ...]\n\
tar -t [-v] -f file.tar [name ...]\n\
Pack files into a new tar file (-c), unpack one (-x) or list what is in it (-t).\n\
  -f  the tar file    -C  the folder to work in    -v  show each name\n\
  -z  pack it with gzip. Names that end in .gz or .tgz do that by themselves.\n\
  -k  keep files that are there. Without it they are replaced.\n\
tar xf file.tar works as well, and so do ZIP files.\n"
        }
        UNSET => b"unset NAME ...\nRemove variables.\n",
        TRASH => {
            b"trash name ...    trash    trash -e\n\
Move something to the Recycle Bin, list what is in it, or empty it for good.\n"
        }
        RESTORE => {
            b"restore name ...\n\
Put something from the Recycle Bin back where it was. If there are several with\n\
this name, the last one deleted comes back.\n"
        }
        EXIT => b"exit\nClose the command line.\n",
        SYSTEMCTL => {
            b"systemctl [status|start|stop|restart|enable|disable|mask|unmask|cat] SERVICE\n\
systemctl list-units    systemctl list-timers    systemctl link FILE\n\
See and control services. enable starts one with chos, disable only when asked, and\n\
mask never. link adds the service or task that a file describes.\n"
        }
        JOURNAL => {
            b"journalctl [-u NAME] [-p err|warning] [-n 20] [-f]\n\
Show the system log. -f goes on showing what is new, until you press Ctrl+C.\n"
        }
        SC => {
            b"sc query|qc|start|stop NAME    sc config NAME start= auto|demand|disabled\n\
sc create NAME binpath= \"COMMAND\" [start= auto] [depend= NAME/NAME]\n\
sc delete NAME\n\
See and control services. A service that you create runs one command line.\n"
        }
        NET => {
            b"net start [SERVICE]    net stop SERVICE [/y]\n\
net user [NAME [/add|/delete]]    net localgroup [GROUP [USER] [/add|/delete]]\n\
Control services, and manage accounts and groups.\n"
        }
        SCHTASKS => {
            b"schtasks /query    schtasks /run|/end|/delete /tn NAME\n\
schtasks /change /tn NAME /enable|/disable, or a new /tr and /sc\n\
schtasks /create /tn NAME /tr \"COMMAND\" /sc TYPE [/mo N] [/d DAYS] [/st HH:MM]\n\
Run a command line at set times. TYPE is once, minute, hourly, daily, weekly,\n\
monthly or onstart. once also needs /sd and a date such as 2026-12-24. DAYS is\n\
mon,thu for weekly, or 1 to 31 for monthly. /f replaces a task that is there.\n"
        }
        CRONTAB => b"crontab -l\nList the scheduled tasks the way cron writes them.\n",
        SHUTDOWN => {
            b"shutdown [/s|/r]    poweroff    reboot\n\
Turn off, or start chos again with /r. Programs with unsaved work ask first.\n"
        }
        ID => b"id [USER]    groups [USER]\nShow the number and the groups of an account.\n",
        USERADD => {
            b"useradd NAME    userdel [-r] NAME\n\
Add an account with a home folder, or remove one. -r also deletes its files.\n\
There are no passwords yet.\n"
        }
        GROUPADD => b"groupadd NAME    groupdel NAME\nAdd or remove a group of accounts.\n",
        USERMOD => {
            b"usermod -aG GROUP USER    gpasswd -a USER GROUP    gpasswd -d USER GROUP\n\
Put an account in a group (-a) or take it out (-d).\n"
        }
        CHOWN => {
            b"chown USER[:GROUP] NAME    chgrp GROUP NAME\n\
Change who a file or folder belongs to. Only for administrators.\n"
        }
        STARTUP => {
            b"startup    startup add PROGRAM    startup remove PROGRAM\n\
List or choose the programs that open when chos starts, such as Calculator.\n"
        }
        TRUE => b"true\nDo nothing, and succeed.\n",
        FALSE => b"false\nDo nothing, and fail.\n",
        _ => b"There is no such command. Type help to see them all.\n",
    }
}
