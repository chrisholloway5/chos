use super::*;
use crate::console::{Action, Key};
use crate::files::{BLOCK, BLOCKS, ENTRIES};
use crate::system::{ASK_CLOSE, ASK_STOP};

/// A PC with a few files in the home folder.
fn pc() -> Pc {
    let mut pc = Pc::new();
    pc.put("/home/me/notes.txt", b"one\ntwo\nthree\n");
    pc.put("/home/me/list.txt", b"pear\napple\nfig\napple\n");
    pc.put("/home/me/Documents/a b.txt", b"space\n");
    pc
}

const HOME: &str =
    "Desktop    Documents  Downloads  list.txt   Music      notes.txt  Pictures   Videos\n";

#[test]
fn ls() {
    let mut pc = pc();
    pc.shows("ls", HOME);
    pc.shows("LS /home", "me\n");
    pc.shows(
        "ls Documents C:\\Users\\me\\notes.txt",
        "Documents:\na b.txt\n\nC:\\Users\\me\\notes.txt\n",
    );
    pc.shows("ls notes.txt Documents", "notes.txt\n\nDocuments:\na b.txt\n");
    pc.shows("ls -1r /home/me/Documents /home", "/home/me/Documents:\na b.txt\n\n/home:\nme\n");
    pc.shows("ls -d Documents", "Documents\n");
    pc.shows("ls -d", ".\n");
    pc.shows("ls -F *s", "Documents:\na b.txt\n\nDownloads:\n\nPictures:\n\nVideos:\n");
    pc.shows(
        "ls -l notes.txt",
        "-rw-r--r-- 1 me        me            14 2026-12-18 05:10 notes.txt\n",
    );
    pc.shows(
        "ls -l / ",
        "total 0\n\
         drwxr-xr-x 1 root      root           0 2026-12-18 05:10 home\n\
         drwxrwxrwt 1 root      root           0 2026-12-18 05:10 tmp\n",
    );
    pc.quiet("touch .hidden");
    pc.shows("ls", HOME);
    pc.shows("ls -a | head -n 1", ".hidden\n");
    pc.shows("ls -R /home/me/Documents /tmp", "/home/me/Documents:\na b.txt\n\n/tmp:\n");
    pc.quiet("mkdir -p t/x/y t/.h/z && touch t/x/f");
    pc.shows("ls -R t", "t:\nx\n\nt/x:\nf  y\n\nt/x/y:\n");
    pc.shows("ls -Ra t", "t:\n.h  x\n\nt/.h:\nz\n\nt/.h/z:\n\nt/x:\nf  y\n\nt/x/y:\n");
    pc.fails("ls nothing", "ls: nothing: There is no such file or folder.\n");
    pc.fails("ls -z", "ls: -z: There is no such option here.");
}

#[test]
fn ls_sorts_by_time_and_size() {
    let mut pc = Pc::new();
    for (i, size) in [5, 900, 0, 70].iter().enumerate() {
        pc.files.now = NOW + [3, 1, 4, 2][i];
        pc.put(&format!("/tmp/f{i}"), &vec![b'x'; *size]);
    }
    pc.shows("ls -t /tmp", "f2  f0  f3  f1\n");
    pc.shows("ls -tr /tmp", "f1  f3  f0  f2\n");
    pc.shows("ls -S /tmp", "f1  f3  f0  f2\n");
    pc.shows("ls -r /tmp", "f3  f2  f1  f0\n");
    pc.shows("dir /b /os c:\\tmp", "f2\nf0\nf3\nf1\n");
    pc.shows("dir /b/o-s \\tmp", "f1\nf3\nf0\nf2\n");
    pc.shows("dir /b /od /tmp", "f1\nf3\nf0\nf2\n");
    pc.shows("dir /b /o-n /tmp", "f3\nf2\nf1\nf0\n");
}

#[test]
fn ls_makes_columns_on_the_screen_only() {
    let mut pc = Pc::new();
    pc.quiet("cd /tmp");
    for i in 0..30 {
        pc.put(&format!("/tmp/name{i:02}"), b"");
    }
    // 8 letters a column fit 12 times in 100, so there are 3 rows, read downwards.
    let text = pc.run("ls");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].starts_with("name00  name03  name06  "), "{text}");
    assert_eq!(pc.run("ls > out; wc -l out"), "31 out\n");
}

#[test]
fn dir() {
    let mut pc = pc();
    pc.shows(
        "dir documents",
        "\n Folder of C:\\Users\\me\\Documents\n\n\
         2026-12-18 05:10                 6 a b.txt\n\
         \n 1 file (6 bytes), 0 folders, 2,048,000 bytes free\n",
    );
    pc.shows(
        "dir /home",
        "\n Folder of C:\\Users\n\n\
         2026-12-18 05:10    <DIR>          me\n\
         \n 0 files (0 bytes), 1 folder, 2,048,000 bytes free\n",
    );
    pc.shows("dir /b *.txt", "list.txt\nnotes.txt\n");
    pc.shows(
        "dir/b *.*",
        "Desktop\nDocuments\nDownloads\nlist.txt\nMusic\nnotes.txt\nPictures\nVideos\n",
    );
    pc.shows(
        "dir /s /b *.txt",
        "C:\\Users\\me\\list.txt\nC:\\Users\\me\\notes.txt\nC:\\Users\\me\\Documents\\a b.txt\n",
    );
    pc.shows("dir /b /ad c:\\users\\me\\D*", "Desktop\nDocuments\nDownloads\n");
    pc.shows("dir /b /a-d", "list.txt\nnotes.txt\n");
    assert!(pc.run("dir notes.txt").contains("14 notes.txt\n"));
    assert!(pc.run("dir /w").contains("[Documents]"));
    assert!(pc.run("dir /s").contains("In total: 3 files (41 bytes), 6 folders"));
    pc.fails("dir *.zip", "dir: *.zip: Nothing fits.");
    pc.fails("dir /z", "dir: /z: There is no such option here.");
    pc.fails("dir nothing\\x", "There is no such file or folder.");
}

#[test]
fn cd_and_pwd() {
    let mut pc = pc();
    pc.shows("pwd", "/home/me\n");
    pc.shows("pwd -W", "C:\\Users\\me\n");
    pc.quiet("cd C:\\Users\\me\\Documents");
    pc.shows("pwd", "/home/me/Documents\n");
    pc.shows("cd -", "/home/me\n");
    pc.quiet("cd..");
    pc.shows("pwd; echo %CD% $PWD", "/home\nC:\\Users /home\n");
    pc.quiet("cd\\");
    pc.shows("pwd", "/\n");
    pc.quiet("cd .. && cd ../../.. && cd \\..\\..");
    pc.shows("pwd", "/\n");
    pc.quiet("cd ~/Documents");
    pc.quiet("cd /d c:/tmp");
    pc.shows("pwd", "/tmp\n");
    pc.quiet("cd");
    pc.shows("pwd", "/home/me\n");
    pc.quiet("chdir /");
    pc.fails("cd nowhere", "cd: nowhere: There is no such file or folder.");
    pc.fails("cd /home/me/notes.txt", "This is a file, not a folder.");
    pc.fails("cd a b", "Put a name with spaces in quotes.");
    pc.fails("cd d:\\", "The only drive is C:.");
    pc.shows("pwd", "/\n");
}

#[test]
fn cat_and_type() {
    let mut pc = pc();
    pc.shows("cat notes.txt", "one\ntwo\nthree\n");
    pc.shows("type C:\\Users\\me\\notes.txt", "one\ntwo\nthree\n");
    pc.shows(
        "cat -n notes.txt 'Documents/a b.txt'",
        "     1  one\n     2  two\n     3  three\n     4  space\n",
    );
    pc.shows("echo hi | cat - notes.txt", "hi\none\ntwo\nthree\n");
    pc.shows("cat < notes.txt", "one\ntwo\nthree\n");
    pc.shows("cat nul /dev/null", "");
    pc.fails("cat", "cat: This needs the name of a file");
    pc.fails("cat Documents", "cat: Documents: This is a folder.");
    // The rest is still shown after a mistake.
    let text = pc.run("cat missing notes.txt");
    assert_eq!(text, "cat: missing: There is no such file or folder.\none\ntwo\nthree\n");
    assert_eq!(pc.status(), 1);
    // Strange files cannot do anything to the screen.
    pc.put("/tmp/odd", b"a\x1b[2Jb\x07\x00c\xff\n");
    pc.shows("cat /tmp/odd", "a[2Jbc\u{fffd}\n");
}

#[test]
fn echo() {
    let mut pc = pc();
    pc.shows("echo hello   world", "hello world\n");
    pc.shows("echo 'a   b' \"c  d\"", "a   b c  d\n");
    pc.shows("echo -n hi; echo", "hi\n");
    pc.shows("echo.", "\n");
    pc.shows("echo.text", "text\n");
    pc.shows("echo -- -n --help /?", "-- -n --help /?\n");
    pc.shows("echo *.txt", "list.txt notes.txt\n");
    pc.shows("echo '*.txt' \"*.txt\" *.zip", "*.txt *.txt *.zip\n");
    pc.shows("echo caf\u{e9} \u{1f600}", "caf\u{e9} \u{1f600}\n");
}

#[test]
fn mkdir() {
    let mut pc = pc();
    pc.quiet("mkdir x \"y z\"");
    pc.quiet("mkdir -p x/1/2 x/1/2");
    pc.quiet("md deep\\er\\est");
    assert!(pc.exists("/home/me/deep/er/est") && pc.exists("/home/me/y z"));
    pc.fails("mkdir x", "mkdir: x: Something with this name is already there.");
    pc.fails("md deep", "Something with this name is already there.");
    pc.fails("mkdir p/q", "There is no such file or folder.");
    pc.fails("mkdir -p notes.txt/q", "This is a file, not a folder.");
    pc.fails("mkdir 'a<b'", "A name cannot contain");
    pc.fails("mkdir a:b", "The only drive is C:.");
    pc.fails("mkdir /here", "You do not have permission.");
    pc.fails("mkdir", "mkdir: This needs a name.");
    pc.fails(&format!("mkdir {}", "n".repeat(65)), "The name is too long.");
}

#[test]
fn rm_and_del() {
    let mut pc = pc();
    pc.quiet("rm notes.txt");
    assert!(!pc.exists("/home/me/notes.txt"));
    pc.fails("rm notes.txt", "There is no such file or folder.");
    pc.quiet("rm -f notes.txt");
    pc.quiet("del /q list.txt");
    pc.fails("rm Documents", "This is a folder. To delete it with everything in it");
    pc.fails("del /s *.txt", "del: /s: There is no such option here.");
    pc.fails("rmdir Documents", "The folder is not empty.");
    pc.quiet("rmdir Music");
    pc.quiet("mkdir -p t/a/b t/c && touch t/a/1 t/a/b/2 t/c/3");
    pc.quiet("rm -rf t Documents");
    pc.shows("ls", "Desktop    Downloads  Pictures   Videos\n");
    pc.quiet("md w\\x && echo hi > w\\x\\y");
    pc.quiet("rd /s /q w");
    assert!(!pc.exists("/home/me/w"));
    pc.fails("rd nothing", "There is no such file or folder.");
    // The way to lose everything is closed.
    pc.fails("rm -rf /", "This is the top folder.");
    pc.fails("rm -rf .", "You are in this folder.");
    pc.fails("rm -rf /home", "You are in this folder.");
    pc.quiet("cd /tmp");
    pc.fails("rm -rf /home", "You do not have permission.");
    assert!(pc.exists("/home"));
    assert_eq!(pc.files.usage().blocks, 0);
}

#[test]
fn cp_and_copy() {
    let mut pc = pc();
    let big: Vec<u8> = (0..70_000u32).map(|i| (i * 7 / 3) as u8).collect();
    pc.put("/home/me/big", &big);
    pc.quiet("cp big big2");
    assert_eq!(pc.contents("/home/me/big2"), big);
    pc.quiet("cp notes.txt list.txt Documents");
    assert_eq!(pc.contents("/home/me/Documents/list.txt"), b"pear\napple\nfig\napple\n");
    // Linux replaces, Windows asks for /y.
    pc.quiet("cp list.txt big2");
    assert_eq!(pc.contents("/home/me/big2").len(), 21);
    pc.fails("copy notes.txt big2", "Add /y to replace it.");
    assert_eq!(pc.contents("/home/me/big2").len(), 21);
    pc.quiet("copy /y notes.txt big2");
    assert_eq!(pc.contents("/home/me/big2").len(), 14);
    pc.quiet("cp -n list.txt big2");
    assert_eq!(pc.contents("/home/me/big2").len(), 14);

    pc.fails("cp Documents d2", "This is a folder. To copy it with everything in it, use cp -r.");
    pc.quiet("mkdir -p Documents/in/deep && echo x > Documents/in/deep/f && cp -r Documents d2");
    pc.shows(
        "find d2",
        "d2\nd2/a b.txt\nd2/in\nd2/in/deep\nd2/in/deep/f\nd2/list.txt\nd2/notes.txt\n",
    );
    assert_eq!(pc.contents("/home/me/d2/in/deep/f"), b"x\n");
    // Into a folder that is there, and then again over itself.
    pc.quiet("cp -r Documents d2 && cp -r Documents d2");
    assert!(pc.exists("/home/me/d2/Documents/in/deep/f"));
    pc.shows("cp -v notes.txt n2", "/home/me/notes.txt -> /home/me/n2\n");

    pc.fails("cp -r d2 d2/x", "A folder cannot be put inside itself.");
    pc.fails("cp notes.txt notes.txt", "Something with this name is already there.");
    assert_eq!(pc.contents("/home/me/notes.txt").len(), 14);
    pc.fails("cp a", "cp: This needs two names.");
    pc.fails("cp notes.txt list.txt nowhere", "nowhere: There is no such file or folder.");
    pc.fails("cp notes.txt list.txt big", "big: This is a file, not a folder.");
    pc.fails("cp notes.txt nowhere/", "There is no such file or folder.");
    pc.files.assert_sound();
}

#[test]
fn copying_keeps_the_mode_and_checks_permissions() {
    let mut pc = pc();
    pc.quiet("chmod 500 notes.txt && cp notes.txt n2");
    assert!(pc.run("ls -l n2").starts_with("-r-x------ "));
    assert_eq!(pc.contents("/home/me/n2"), b"one\ntwo\nthree\n");
    pc.quiet("chmod 000 notes.txt");
    pc.fails("cp notes.txt n3", "/home/me/notes.txt: You do not have permission.");
    assert!(!pc.exists("/home/me/n3"));
    pc.fails("cp list.txt /home", "You do not have permission.");
}

#[test]
fn mv_move_and_ren() {
    let mut pc = pc();
    pc.quiet("mv notes.txt n.txt");
    pc.quiet("mv n.txt list.txt Documents");
    pc.shows("ls Documents", "a b.txt   list.txt  n.txt\n");
    pc.quiet("move Documents\\n.txt .");
    pc.quiet("echo new > list.txt");
    pc.fails("move Documents\\list.txt .", "Add /y to replace it.");
    pc.quiet("mv -n Documents/list.txt .");
    assert_eq!(pc.contents("/home/me/list.txt"), b"new\n");
    pc.quiet("move /y Documents\\list.txt .");
    assert_eq!(pc.contents("/home/me/list.txt").len(), 21);
    pc.shows("mv -v n.txt m.txt", "/home/me/n.txt -> /home/me/m.txt\n");

    pc.quiet("ren m.txt M.TXT");
    pc.shows("ls -1 *.txt", "list.txt\nM.TXT\n");
    pc.quiet("ren *.txt *.bak");
    pc.shows("ls -1 *.bak", "list.bak\nM.bak\n");
    pc.quiet("ren Documents Docs");
    pc.fails("ren list.bak M.bak", "Something with this name is already there.");
    pc.fails("ren list.bak Docs\\x", "The new name cannot have a folder in it.");
    pc.fails("ren list.bak M.bak x", "Several names need a new ending");
    pc.quiet("touch .x && ren .x *.y");
    assert!(pc.exists("/home/me/.x.y"));
    pc.fails("mv Docs Docs/in", "A folder cannot be put inside itself.");
    pc.fails("mv / x", "You do not have permission.");
    // The folder we are in can move, and we move with it.
    pc.quiet("cd Docs && mv ../Docs ../D");
    pc.shows("/bin/pwd || pwd", "/bin/pwd: chos does not have this command. Type help to see the ones it has.\n/home/me/D\n");
}

#[test]
fn touch() {
    let mut pc = pc();
    pc.system.now = NOW + 3600;
    pc.quiet("touch notes.txt new.txt");
    assert!(pc.run("ls -l notes.txt").contains("2026-12-18 06:10"));
    assert_eq!(pc.contents("/home/me/new.txt"), b"");
    pc.fails("touch no/where", "There is no such file or folder.");
    pc.fails("touch x/", "There is no such file or folder.");
    pc.fails("touch /x", "You do not have permission.");
}

#[test]
fn find() {
    let mut pc = pc();
    pc.quiet("mkdir -p t/Sub && touch t/one.TXT t/Sub/two.txt t/Sub/three.md");
    pc.shows("find t", "t\nt/one.TXT\nt/Sub\nt/Sub/three.md\nt/Sub/two.txt\n");
    pc.shows("find t -name *.txt", "t/Sub/two.txt\n");
    pc.shows("find t -iname '*.txt' -type f", "t/one.TXT\nt/Sub/two.txt\n");
    pc.shows("find t -type d", "t\nt/Sub\n");
    pc.shows("find t -maxdepth 1 -print", "t\nt/one.TXT\nt/Sub\n");
    pc.quiet("cd t");
    pc.shows("find", ".\n./one.TXT\n./Sub\n./Sub/three.md\n./Sub/two.txt\n");
    pc.shows("find .\\Sub", ".\\Sub\n.\\Sub\\three.md\n.\\Sub\\two.txt\n");
    pc.fails("find -size 3", "find: -size: There is no such option here.");
    pc.fails("find -type x", "find: -type: What comes after this is missing or wrong.");
    pc.fails("find -name", "What comes after this is missing or wrong.");
    pc.fails("find nothing", "find: nothing: There is no such file or folder.");
    // The Windows command of the same name looks inside files.
    pc.quiet("cd ..");
    pc.shows("find \"o\" notes.txt", "one\ntwo\n");
    pc.shows("find /i \"TWO\" notes.txt", "two\n");
    pc.shows("tasklist | find \"notepad\"", "      7  me            2.0M  notepad\n");
}

#[test]
fn grep_and_findstr() {
    let mut pc = pc();
    pc.shows("grep t notes.txt", "two\nthree\n");
    pc.shows("grep -n T -i notes.txt", "2:two\n3:three\n");
    pc.shows("grep -v t notes.txt", "one\n");
    pc.shows("grep -c e notes.txt list.txt", "notes.txt:2\nlist.txt:3\n");
    pc.shows("grep -l p notes.txt list.txt", "list.txt\n");
    pc.shows("grep -h apple list.txt notes.txt", "apple\napple\n");
    pc.shows("grep '^t.*e$' notes.txt", "three\n");
    pc.shows("grep -E 'one|fig' notes.txt list.txt", "notes.txt:one\nlist.txt:fig\n");
    pc.shows("grep -r space .", "./Documents/a b.txt:space\n");
    pc.shows("grep -rn space c:\\users\\me", "c:\\users\\me\\Documents\\a b.txt:1:space\n");
    pc.shows("grep -q one notes.txt && echo yes", "yes\n");
    pc.shows("echo a.b | grep -F .", "a.b\n");
    pc.shows("cat notes.txt | grep w", "two\n");
    assert_eq!(pc.run("grep nothing notes.txt"), "");
    assert_eq!(pc.status(), 1);
    pc.fails("grep '[' notes.txt", "The search text has a [ without a matching ].");
    pc.fails("grep -E '(a)' notes.txt", "Groups ( ) and counts { } are not supported yet.");
    pc.fails("grep one Documents", "grep: Documents: This is a folder.");
    pc.fails("grep one missing", "grep: missing: There is no such file or folder.");
    assert_eq!(pc.status(), 2);

    pc.shows("findstr \"one fig\" notes.txt list.txt", "notes.txt:one\nlist.txt:fig\n");
    pc.shows("findstr /i /n /c:\"HREE\" notes.txt", "3:three\n");
    pc.shows("findstr /v /i O notes.txt", "three\n");
    pc.shows("findstr /s /m space *", "Documents\\a b.txt\n".replace('\\', "/").as_str());
    pc.put("/tmp/last", b"no new line");
    pc.shows("grep new /tmp/last", "no new line\n");
}

#[test]
fn head_tail_wc() {
    let mut pc = pc();
    pc.put("/tmp/n", (1..=50).map(|n| format!("{n}\n")).collect::<String>().as_bytes());
    pc.shows("head -n 2 /tmp/n", "1\n2\n");
    pc.shows("head -3 /tmp/n", "1\n2\n3\n");
    pc.shows("head /tmp/n | wc -l", "10\n");
    pc.shows("head -c 4 /tmp/n", "1\n2\n");
    pc.shows("head -n 0 /tmp/n", "");
    pc.shows("tail -n2 /tmp/n", "49\n50\n");
    pc.shows("tail -1 < /tmp/n", "50\n");
    pc.shows("tail /tmp/n | head -1", "41\n");
    pc.shows("tail -n +49 /tmp/n", "49\n50\n");
    pc.shows("tail -c 3 /tmp/n", "50\n");
    pc.shows("tail -n 0 /tmp/n", "");
    pc.shows("head -n 1 notes.txt list.txt", "==> notes.txt <==\none\n\n==> list.txt <==\npear\n");
    pc.shows(
        "tail -n 1 notes.txt list.txt",
        "==> notes.txt <==\nthree\n\n==> list.txt <==\napple\n",
    );
    pc.fails("head -n x notes.txt", "This needs a number after it.");
    pc.fails("tail -f notes.txt", "tail: -f: There is no such option here.");
    pc.shows("wc notes.txt", "      3       3      14 notes.txt\n");
    pc.shows("wc -l notes.txt", "3 notes.txt\n");
    pc.shows("echo a b c | wc", "      1       3       6\n");
    pc.shows("wc -w notes.txt list.txt", "      3 notes.txt\n      4 list.txt\n      7 total\n");
}

#[test]
fn sort() {
    let mut pc = pc();
    pc.shows("sort list.txt", "apple\napple\nfig\npear\n");
    pc.shows("sort -u list.txt", "apple\nfig\npear\n");
    pc.shows("sort /r list.txt", "pear\nfig\napple\napple\n");
    pc.put("/tmp/n", b"10 x\n9\n-3\n9.5\n\nabc\n100");
    pc.shows("sort -n /tmp/n", "-3\n\nabc\n9\n9.5\n10 x\n100\n");
    pc.put("/tmp/c", b"b\nA\na\nB\n");
    pc.shows("sort /tmp/c", "A\nB\na\nb\n");
    pc.shows("sort -f /tmp/c", "A\na\nb\nB\n");
    pc.shows("sort list.txt /tmp/c | tail -1", "pear\n");
    let lines = "\n".repeat(32_769);
    pc.put("/tmp/many", lines.as_bytes());
    pc.fails("sort /tmp/many", "There are too many lines to sort.");
}

#[test]
fn clear_date_and_names() {
    let mut pc = pc();
    pc.shows("echo gone; cls; echo here", "here\n");
    pc.shows("echo gone; clear", "");
    pc.shows("date", "Fri Dec 18 05:10:52 UTC 2026\n");
    pc.shows("date /t", "Fri 2026-12-18\n");
    pc.shows("date +%Y-%m-%d_%H:%M", "2026-12-18_05:10\n");
    pc.shows("date \"+%A %j %%\"", "Friday 352 %\n");
    pc.fails("date +%Q", "The format has a % code that is not supported.");
    pc.fails("date 2020", "The date cannot be set here.");
    pc.system.zone = -330;
    pc.shows("date", "Thu Dec 17 23:40:52 UTC-05:30 2026\n");
    pc.shows("date -u +%H", "05\n");
    let version = env!("CARGO_PKG_VERSION");
    pc.shows("uname", "chos\n");
    pc.shows("uname -a", &format!("chos {version} nvptx64\n"));
    pc.shows("uname -m", "nvptx64\n");
    pc.shows("ver", &format!("chos {version}\n"));
    pc.shows("whoami", "me\n");
}

#[test]
fn chmod() {
    let mut pc = pc();
    let mode = |pc: &mut Pc, path: &str| pc.run(&format!("ls -ld {path}"))[..10].to_string();
    pc.quiet("chmod 640 notes.txt");
    assert_eq!(mode(&mut pc, "notes.txt"), "-rw-r-----");
    pc.quiet("chmod u+x,go=r notes.txt");
    assert_eq!(mode(&mut pc, "notes.txt"), "-rwxr--r--");
    pc.quiet("chmod -w notes.txt");
    assert_eq!(mode(&mut pc, "notes.txt"), "-r-xr--r--");
    pc.fails("echo x > notes.txt", "notes.txt: You do not have permission.");
    pc.quiet("chmod -R go-rwx Documents");
    assert_eq!(mode(&mut pc, "'Documents/a b.txt'"), "-rw-------");
    pc.quiet("chmod a+rX Documents notes.txt list.txt");
    assert_eq!(mode(&mut pc, "Documents"), "drwxr-xr-x");
    assert_eq!(mode(&mut pc, "list.txt"), "-rw-r--r--");
    pc.quiet("chmod 1777 Music");
    assert_eq!(mode(&mut pc, "Music"), "drwxrwxrwt");
    for bad in ["8", "9", "77777", "u~x", "u+q", "hello", "4755"] {
        pc.fails(&format!("chmod {bad} notes.txt"), "This is not a mode.");
    }
    pc.fails("chmod 777 /", "You do not have permission.");
}

#[test]
fn programs() {
    let mut pc = pc();
    let title = "    PID  USER        MEMORY  NAME\n";
    let mine = "      7  me            2.0M  notepad\n";
    pc.shows("ps", &format!("{title}{mine}"));
    let all = format!(
        "{title}      1  root          2.0M  desktop\n{mine}      8  1001          2.0M  paint\n"
    );
    for line in ["ps aux", "ps -ef", "ps -A", "tasklist"] {
        pc.shows(line, &all);
    }
    pc.quiet("kill 7");
    assert_eq!(pc.system.tasks[1].ask, ASK_CLOSE);
    pc.quiet("kill -9 7");
    assert_eq!(pc.system.tasks[1].ask, ASK_STOP);
    pc.quiet("kill 7");
    assert_eq!(pc.system.tasks[1].ask, ASK_STOP);
    pc.system.tasks[1].ask = 0;
    pc.shows("taskkill /im NotePad", "Asked to close: notepad, number 7.\n");
    pc.shows("taskkill /f /pid 7", "Stopping notepad, number 7.\n");
    assert_eq!(pc.system.tasks[1].ask, ASK_STOP);
    pc.fails("kill 1", "This is part of the system and has to keep running.");
    pc.fails("kill 8", "You do not have permission.");
    pc.fails("kill 99", "There is no such program.");
    pc.fails("kill notepad", "This is not a number.");
    pc.fails("kill -5 7", "Only -9 and -15 are supported.");
    pc.fails("kill -9", "This needs the number of a program.");
    pc.fails("kill 99999999999999999999999", "This is not a number.");
    assert_eq!((pc.system.tasks[0].ask, pc.system.tasks[2].ask), (0, 0));
}

#[test]
fn free_and_df() {
    let mut pc = pc();
    pc.shows(
        "free",
        "               total        used        free\nMem:            1000         250         750\n",
    );
    pc.shows(
        "free -h",
        "               total        used        free\nMem:           1000K        250K        750K\n",
    );
    pc.shows(
        "df",
        "Drive         KiB      Used      Free  Use%  Files\n\
         C:           2048        48      2000    3%  14 of 256\n\
         This drive is kept in memory. Turning off the PC erases it.\n",
    );
    assert!(pc.run("df -h").contains("C:           2.0M       48K      1.9M"));
}

#[test]
fn history_and_help() {
    let mut pc = pc();
    for line in ["echo one", "echo one", "echo two"] {
        for byte in line.bytes() {
            pc.terminal.type_letter(byte as u32);
        }
        pc.terminal.press(Key::Enter, false, &mut pc.files, &mut pc.system);
        while pc.terminal.step(&mut pc.files, &mut pc.system, 100) == State::Busy {}
    }
    pc.shows("history", "    1  echo one\n    2  echo two\n");
    pc.quiet("history -c && history");
    let list = pc.run("help");
    assert!(list.contains("grep, findstr") && list.contains("*.txt"), "{list}");
    let usage = pc.run("help ls");
    assert!(usage.starts_with("ls [-l]"), "{usage}");
    assert_eq!(pc.run("man ls"), usage);
    assert_eq!(pc.run("ls --help"), usage);
    assert_eq!(pc.run("dir /?"), pc.run("help dir"));
    pc.fails("help nano", "There is no such command.");
    pc.fails("nano x", "nano: chos does not have this command.");
    assert_eq!(pc.status(), 127);
    // Every command that can be typed has its own help, and none is too long to show.
    for i in 0..crate::help::NAMES {
        let command = crate::help::name(i).command;
        let usage = crate::help::usage(command);
        assert!(!same_text(usage, crate::help::usage(0)) && usage.len() < 1500);
        assert!(usage.ends_with(b"\n"));
    }
}

fn same_text(a: &[u8], b: &[u8]) -> bool {
    a == b
}

#[test]
fn variables() {
    let mut pc = pc();
    pc.shows("echo $HOME %userprofile% ${USER}x $nope.", "/home/me C:\\Users\\me mex .\n");
    pc.shows("echo '$HOME' \"$USER\" %nope% 100%", "$HOME me %nope% 100%\n");
    pc.shows(
        "A=1; export B='two words' C=3; set D=four  five; echo $a $B $C %D%",
        "1 two words 3 four five\n",
    );
    pc.shows("set A", "A=1\n");
    pc.quiet("unset A B");
    pc.shows("echo [$A]", "[]\n");
    assert!(pc.run("env").contains("TEMP=/tmp\n"));
    pc.shows("false; echo $?; echo %errorlevel%", "1\n0\n");
    // A variable is never split into words or used as a pattern.
    pc.shows("X='*.txt  y'; echo $X", "*.txt  y\n");
    pc.fails("1A=3", "does not have this command");
    pc.fails("set 1A=3", "The name of a variable can only have letters");
    pc.fails("A=1 echo hi", "Setting a variable for just one command is not supported.");
    pc.fails("set NOPE", "There is no such variable.");
    pc.fails("echo ${}", "needs the name of a variable");
    for i in 0..40 {
        pc.run(&format!("V{i}=x"));
    }
    pc.fails("LAST=1", "There are too many variables.");
}

#[test]
fn pipes_and_files() {
    let mut pc = pc();
    pc.shows("cat list.txt | sort | head -n 1 | wc -c", "6\n");
    pc.quiet("echo a > f && echo b >> f");
    assert_eq!(pc.contents("/home/me/f"), b"a\nb\n");
    pc.quiet("sort < list.txt > sorted");
    assert_eq!(pc.contents("/home/me/sorted"), b"apple\napple\nfig\npear\n");
    pc.quiet("> e echo first");
    assert_eq!(pc.contents("/home/me/e"), b"first\n");
    // A file is emptied even if nothing is written.
    pc.quiet("cat nul > e");
    assert_eq!(pc.contents("/home/me/e"), b"");
    pc.quiet("echo gone > nul");
    pc.quiet("echo gone > /dev/null");
    assert!(!pc.exists("/home/me/nul"));
    pc.quiet("cat missing 2> /dev/null || true");
    pc.shows("cat missing 2>&1 | grep -c such", "1\n");
    pc.fails("echo x > Documents", "Documents: This is a folder.");
    pc.fails("echo x > /x", "/x: You do not have permission.");
    pc.fails("cat < missing", "missing: There is no such file or folder.");
    pc.fails("cat missing 2> log", "Errors can only go to /dev/null");
    // Reading what is being written would destroy it or never end.
    pc.fails("cat f > f", "The output goes to this file");
    pc.fails("sort f | cat - f >> f", "The output goes to this file");
    pc.shows("grep -r pear . > out; cat out", "./list.txt:pear\n./sorted:pear\n");
    // A command that stops early stops the ones before it.
    pc.put("/tmp/long", &b"line\n".repeat(50_000));
    let before = std::time::Instant::now();
    pc.shows("cat /tmp/long /tmp/long /tmp/long | head -n 1", "line\n");
    assert!(before.elapsed().as_secs() < 5);
    pc.shows("cat /tmp/long | cat | cat | cat | cat | wc -c", "250000\n");
}

#[test]
fn joining_commands() {
    let mut pc = pc();
    pc.shows("true && echo yes || echo no", "yes\n");
    pc.shows("false && echo yes || echo no", "no\n");
    pc.shows("false && echo a && echo b; echo c", "c\n");
    pc.shows("true || echo a || echo b & echo c", "c\n");
    pc.shows("echo a;echo b;", "a\nb\n");
    pc.shows("echo a # not this; echo b", "a\n");
    pc.quiet("   ");
    pc.quiet("");
    for (line, text) in [
        ("echo 'a", "A quote is opened but never closed."),
        ("| cat", "There is a command missing before"),
        ("echo a | | cat", "There is a command missing before"),
        ("echo a &&", "There is a command missing at the end."),
        ("echo a |", "There is a command missing at the end."),
        (";", "There is a command missing before"),
        ("echo a >", "There is a file name missing"),
        ("> f", "There is a command missing before"),
        ("cat nul &", "Running commands in the background is not supported yet."),
        ("echo $(ls)", "are not supported yet."),
        ("echo `ls`", "are not supported yet."),
        ("cat << X", "<< is not supported yet."),
        ("cat a 2>&3", "Only 2> and 2>&1 are supported"),
        ("ls | ls | ls | ls | ls | ls | ls", "The limit is 6."),
        ("echo \u{7}", "The line contains a control code."),
    ] {
        pc.fails(line, text);
        assert_eq!(pc.status(), 2);
    }
    // Nothing runs if there is a mistake anywhere in the line.
    pc.fails("rm notes.txt; echo 'oops", "A quote is opened but never closed.");
    assert!(pc.exists("/home/me/notes.txt"));
}

#[test]
fn wildcards() {
    let mut pc = pc();
    pc.quiet("mkdir -p a1/x a2/x b1 && touch a1/x/f1 a1/x/g a2/x/f2 a1/.f b1/f3");
    pc.shows("echo a?/x/f*", "a1/x/f1 a2/x/f2\n");
    pc.shows("echo a1\\x\\*", "a1\\x\\f1 a1\\x\\g\n");
    pc.shows("echo C:\\Users\\me\\a*\\x\\g", "C:\\Users\\me\\a1\\x\\g\n");
    pc.shows("echo */", "a1/ a2/ b1/ Desktop/ Documents/ Downloads/ Music/ Pictures/ Videos/\n");
    pc.shows("echo ?1", "a1 b1\n");
    pc.shows("echo A1/*", "A1/x\n");
    pc.shows("echo a1/.*", "a1/.f\n");
    pc.shows("echo D*.*", "D*.*\n");
    pc.shows("cd b1 && echo *.* ../b1/?3 C:* && cd ..", "f3 ../b1/f3 C:f3\n");
    pc.shows("echo \"a\"*", "a1 a2\n");
    pc.shows("echo 'a*'*", "a**\n");
    pc.shows("cat Documents/*", "space\n");
    pc.quiet("rm a1/x/*");
    pc.shows("ls a1/x", "");
    pc.quiet("cd /tmp");
    for i in 0..200 {
        pc.put(&format!("/tmp/file-with-a-long-name-{i:03}"), b"");
    }
    pc.shows("echo * * | wc -w", "400\n");
    pc.fails("echo * * * *", "There are too many names.");
    pc.quiet("rm *");
    pc.shows("ls", "");
}

#[test]
fn trash_and_restore() {
    let mut pc = pc();
    pc.shows("trash", "The Recycle Bin is empty.\n");
    pc.quiet("trash notes.txt Documents");
    pc.shows(
        "trash",
        "2026-12-18 05:10    <DIR>          Documents  from C:\\Users\\me\n\
         2026-12-18 05:10                14 notes.txt  from C:\\Users\\me\n",
    );
    pc.shows("restore documents", "Back in C:\\Users\\me\\Documents\n");
    assert_eq!(pc.contents("/home/me/Documents/a b.txt"), b"space\n");
    // The last one deleted comes back first.
    pc.system.now += 60;
    pc.quiet("echo newer > notes.txt && trash notes.txt");
    pc.run("restore notes.txt");
    assert_eq!(pc.contents("/home/me/notes.txt"), b"newer\n");
    pc.fails("restore notes.txt", "Something with this name is already there.");
    pc.fails("restore x", "This is not in the Recycle Bin.");
    pc.fails("trash .", "You are in this folder.");
    pc.quiet("trash Documents && trash -e");
    pc.shows("trash", "The Recycle Bin is empty.\n");
    assert_eq!(pc.files.usage().blocks, 2);
    pc.files.assert_sound();
}

#[test]
fn emptying_the_bin_stops_at_what_cannot_be_deleted() {
    let mut pc = pc();
    let shared = pc.files.find(ME, Id::TOP, b"/home/me/Music").unwrap();
    let theirs = pc.files.create(ROOT, shared, b"theirs", crate::files::FOLDER).unwrap();
    pc.files.create(ROOT, theirs, b"f", FILE).unwrap();
    pc.quiet("trash Music");
    pc.fails("trash -e", "You do not have permission.");
    pc.files.assert_sound();
}

#[test]
fn a_full_disk() {
    let mut pc = pc();
    pc.put("/tmp/big", &vec![b'x'; BLOCK * (BLOCKS - 6)]);
    pc.put("/home/me/small", &vec![b's'; BLOCK * 3]);
    // Nothing is left of the copy, and the old file is not harmed.
    let blocks = pc.files.usage().blocks;
    pc.fails("cp small small2", "The disk is full.");
    assert!(!pc.exists("/home/me/small2"));
    pc.fails("cp /tmp/big small", "The disk is full.");
    assert_eq!(pc.contents("/home/me/small"), vec![b's'; BLOCK * 3]);
    assert_eq!(pc.files.usage().blocks, blocks);
    pc.fails("cat /tmp/big > out", "out: The disk is full.");
    pc.fails("echo x > y", "y: The disk is full.");
    pc.quiet("rm -f /tmp/big out");
    pc.quiet("echo x > y");
    for i in 0..ENTRIES - pc.files.usage().entries as usize {
        pc.put(&format!("/tmp/{i}"), b"");
    }
    pc.fails("touch one-more", "There are too many files.");
    pc.fails("cp y one-more", "There are too many files.");
    pc.fails("mkdir one-more", "There are too many files.");
    pc.fails("echo x > one-more", "one-more: There are too many files.");
    pc.files.assert_sound();
}

#[test]
fn others_are_kept_out() {
    let mut pc = pc();
    pc.quiet("chmod 700 ../me && chmod 600 notes.txt");
    pc.terminal.shell.start(&pc.files, STRANGER, b"stranger");
    // Without a home folder, the session starts at the top.
    pc.shows("pwd", "/\n");
    for line in [
        "cat /home/me/notes.txt",
        "cd /home/me",
        "ls /home/me",
        "dir C:\\Users\\me",
        "rm -rf /home/me",
        "rm /home/me/notes.txt",
        "cp /home/me/notes.txt /tmp/n",
        "cp -r /home/me /tmp/all",
        "mv /home/me /tmp",
        "ren /home/me you",
        "trash /home/me",
        "echo x >> /home/me/notes.txt",
        "cat < /home/me/notes.txt",
        "grep -r one /home",
        "find /home",
        "chmod 777 /home/me",
        "touch /home/me/x",
        "mkdir /home/me/x",
    ] {
        pc.fails(line, "You do not have permission.");
    }
    assert_eq!(pc.contents("/home/me/notes.txt"), b"one\ntwo\nthree\n");
    pc.shows("echo /home/me/*", "/home/me/*\n");
    pc.files.assert_sound();
}

#[test]
fn lines_typed_while_a_command_runs_wait_for_their_turn() {
    let mut pc = pc();
    let mut typed = |text: &str| {
        for c in text.chars() {
            let key = match c {
                '\n' => Key::Enter,
                '<' => Key::Backspace,
                '^' => Key::Interrupt,
                _ => {
                    pc.terminal.type_letter(c as u32);
                    continue;
                }
            };
            pc.terminal.press(key, false, &mut pc.files, &mut pc.system);
        }
    };
    typed("\n\n^");
    typed("echo one\necho two\necho thé€<<ree\necho fo");
    pc.terminal.paste(b"ur\n!");
    while pc.terminal.step(&mut pc.files, &mut pc.system, 1) == State::Busy {}
    let shown = pc.terminal.console.text();
    let lines: Vec<&str> = shown.lines().map(|l| l.rsplit("> ").next().unwrap()).collect();
    // Ctrl+C took back the second Enter, and the last line still waits for one.
    let mut want = vec!["", "^C", "echo one", "one", "echo two", "two", "echo three", "three"];
    want.push("echo four !");
    assert!(lines.ends_with(&want), "{shown}");
}

#[test]
fn exit_closes_the_window() {
    let mut pc = pc();
    for byte in "echo a; exit; echo b".bytes() {
        pc.terminal.type_letter(byte as u32);
    }
    assert_eq!(pc.terminal.press(Key::Enter, false, &mut pc.files, &mut pc.system), Action::None);
    let mut state = State::Busy;
    while state == State::Busy {
        state = pc.terminal.step(&mut pc.files, &mut pc.system, 5);
    }
    assert_eq!(state, State::Closed);
    assert!(pc.terminal.console.text().ends_with("> echo a; exit; echo b\na\n"));
}

#[test]
fn the_current_folder_can_disappear() {
    let mut pc = pc();
    pc.quiet("cd Documents");
    let folder = pc.files.find(ME, Id::TOP, b"/home/me/Documents").unwrap();
    pc.files.recycle(ME, folder).unwrap();
    let text = pc.run("pwd");
    assert_eq!(
        text,
        "The folder you were in is gone, so you are now in C:\\Users\\me.\n/home/me\n"
    );
}

/// A command must give up its turn in time, however much there is to do.
#[test]
fn long_jobs_are_cut_into_steps() {
    let mut pc = pc();
    pc.put("/tmp/long", &vec![b'x'; 100_000]);
    pc.terminal.console.clear();
    let mut world =
        World { files: &mut pc.files, system: &mut pc.system, console: &mut pc.terminal.console };
    let shell = &mut pc.terminal.shell;
    shell.run(b"cp /tmp/long /tmp/copy", &mut world);
    let mut steps = 0;
    while shell.step(&mut world, 100) == State::Busy {
        steps += 1;
        assert!(shell.spent <= 100 + crate::shell::OVER);
    }
    assert!(steps > 25, "only {steps} steps");
}

/// Following a long path through a full folder takes time too, so it has to count.
#[test]
fn long_paths_are_cut_into_steps() {
    let mut pc = pc();
    pc.quiet("mkdir /tmp/z");
    let path = format!("/tmp/{}", "z/../".repeat(100));
    pc.quiet(&format!("A={path}"));
    pc.work = 1;
    pc.worst = 0;
    pc.run("cat $A $A $A $A $A $A $A $A; cp -r $A $A $A > $A; ls $A*; cat < $A");
    assert!(pc.worst > 400, "long paths did not count: {}", pc.worst);
    assert!(pc.worst <= crate::shell::OVER, "{}", pc.worst);
}

#[test]
fn a_command_can_be_stopped() {
    let mut pc = pc();
    pc.put("/tmp/long", &vec![b'x'; 100_000]);
    for byte in "cp /tmp/long /tmp/copy; echo after".bytes() {
        pc.terminal.type_letter(byte as u32);
    }
    pc.terminal.press(Key::Enter, false, &mut pc.files, &mut pc.system);
    for _ in 0..5 {
        assert_eq!(pc.terminal.step(&mut pc.files, &mut pc.system, 100), State::Busy);
    }
    // Nobody else can look at it until it is complete and has its own permissions.
    let copy = pc.files.find(ME, Id::TOP, b"/tmp/copy").unwrap();
    assert_eq!(pc.files.info(copy).unwrap().mode, 0o600);
    pc.terminal.press(Key::Interrupt, false, &mut pc.files, &mut pc.system);
    assert!(!pc.exists("/tmp/copy"), "half a copy stayed behind");
    assert_eq!(pc.terminal.step(&mut pc.files, &mut pc.system, 100), State::Idle);
    let text = pc.terminal.console.text();
    assert!(text.ends_with("^C\nC:\\Users\\me> "), "{text}");
    assert_eq!(pc.status(), 130);
}

#[test]
fn open_asks_the_desktop() {
    let mut pc = pc();
    pc.quiet("open notes.txt");
    assert_eq!(pc.system.open, pc.files.find(ME, Id::TOP, b"/home/me/notes.txt").unwrap());
    pc.quiet("start C:\\Users");
    assert_eq!(pc.system.open, pc.files.find(ME, Id::TOP, b"/home").unwrap());
    pc.quiet("cd Documents && open");
    assert_eq!(pc.system.open, pc.files.find(ME, Id::TOP, b"/home/me/Documents").unwrap());
    let before = pc.system.open;
    pc.fails("open nothing", "There is no such file or folder.");
    pc.fails("open a b", "Open one thing at a time.");
    assert_eq!(pc.system.open, before);
}

#[test]
fn describe_waits_for_the_screen() {
    let mut pc = Pc::new();
    // Without one it says so in the end.
    pc.fails("describe", "There is no screen to describe.");
    pc.screen = Some("window: Files\n  button: Back\n  list: Files, 1 of 3\n");
    pc.shows("describe", "window: Files\n  button: Back\n  list: Files, 1 of 3\n");
    pc.shows("describe | grep -c list", "1\n");
    pc.shows("describe | head -n 1; describe | wc -l", "window: Files\n3\n");
    pc.screen = Some("");
    pc.shows("describe", "");
}

#[test]
fn the_desktop_gets_the_whole_line() {
    let mut pc = Pc::new();
    pc.fails("firewall", "Nothing here can answer this.");
    pc.system.request.state = 0;
    pc.desktop = true;
    pc.shows("firewall", "firewall\n");
    pc.shows(
        "firewall block 'task manager'  to $HOME",
        "firewall block \"task manager\" to /home/me\n",
    );
    pc.shows("systemctl stop 'a \"b\" c'", "systemctl stop \"a \"\"b\"\" c\"\n");
    pc.shows("ufw deny 22/tcp | wc -w", "3\n");
    pc.shows("firewall no || echo failed", "firewall no\nfailed\n");
    pc.shows("firewall no; ufw; echo $?", "firewall no\nufw\n0\n");
    // Half an order could mean something else, so too much is refused.
    pc.fails(&format!("firewall {}", "x".repeat(600)), "This line is too long.");
    pc.shows("ufw on", "ufw on\n");
}

#[test]
fn notify_joins_its_words() {
    let mut pc = Pc::new();
    pc.quiet("notify Tea is 'ready  now'");
    assert_eq!(pc.system.notify.bytes(), b"Tea is ready  now");
    pc.quiet("true && notify \"$HOME\"");
    assert_eq!(pc.system.notify.bytes(), b"/home/me");
    let long = "x".repeat(300);
    pc.quiet(&format!("notify {long}"));
    assert_eq!(pc.system.notify.len(), 120);
    pc.fails("notify", "notify");
}

#[test]
fn zip_and_unzip() {
    let mut pc = pc();
    pc.shows("zip work notes.txt Documents", "notes.txt\nDocuments/\nDocuments/a b.txt\n");
    pc.fails("zip work.zip notes.txt", "zip: work.zip: Something with this name is already there.");
    pc.shows("zip -q all.zip .; ls all.zip", "all.zip\n");
    assert!(pc.run("unzip -l all").contains("Documents/a b.txt"));
    let list = pc.run("unzip -l work.zip");
    let line = list.lines().next().unwrap();
    assert!(
        line.starts_with("            14  2026-12-18 ") && line.ends_with("  notes.txt"),
        "{list}"
    );
    pc.shows("mkdir x; cd x; unzip ../work", "notes.txt\nDocuments\nDocuments/a b.txt\n");
    pc.shows("cat notes.txt 'Documents/a b.txt'", "one\ntwo\nthree\nspace\n");
    pc.fails("unzip ../work", "unzip: notes.txt: Something with this name is already there.");
    pc.quiet("echo new > notes.txt; unzip -oq ../work.zip");
    pc.shows("cat notes.txt", "one\ntwo\nthree\n");
    // Only some of it, into a folder that is not there yet.
    pc.shows("unzip ../work.zip 'Documents/a b.txt' -d only", "Documents/a b.txt\n");
    pc.shows("find only -type f", "only/Documents/a b.txt\n");
    pc.fails(
        "unzip ../work.zip nothing -d only",
        "unzip: nothing: There is nothing with this name",
    );
    pc.shows("cd ..; unzip -q work.zip -d 'new one'; ls -1 'new one'", "Documents\nnotes.txt\n");
    // Names are kept as they were typed, but never lead out of a folder.
    pc.shows(
        "zip up.zip ../me/notes.txt ./list.txt C:\\Users\\me\\Documents",
        "me/notes.txt\nlist.txt\nUsers/me/Documents/\nUsers/me/Documents/a b.txt\n",
    );
    pc.fails("zip bad.zip missing", "zip: There is nothing to pack, so nothing was made.");
    assert!(!pc.exists("/home/me/bad.zip"));
    pc.fails("unzip notes.txt", "unzip: This is not a ZIP or tar file");
    pc.fails("unzip missing", "unzip: missing: There is no such file or folder.");
    pc.fails("unzip Documents", "unzip: Documents: This is a folder.");
    pc.fails("unzip work.zip -d", "Put a space and then a name");
    pc.fails("unzip work.zip -d notes.txt", "unzip: notes.txt: This is a file, not a folder.");
    pc.fails("zip work.zip", "This needs two names.");
    // There is one packer, so in a pipe they take turns.
    pc.shows("zip 1 list.txt | zip 2 notes.txt", "notes.txt\n");
    assert!(pc.exists("/home/me/1.zip") && pc.exists("/home/me/2.zip"));
}

#[test]
fn tar() {
    let mut pc = pc();
    pc.quiet("tar -cf a.tar notes.txt Documents");
    pc.shows("tar -tf a.tar", "notes.txt\nDocuments/\nDocuments/a b.txt\n");
    pc.shows("tar czvf b.tgz Documents", "Documents/\nDocuments/a b.txt\n");
    pc.quiet("tar -cf c.tar.gz notes.txt");
    assert_eq!(pc.contents("/home/me/b.tgz")[..2], [0x1f, 0x8b]);
    assert_eq!(pc.contents("/home/me/c.tar.gz")[..2], [0x1f, 0x8b]);
    assert_eq!(pc.contents("/home/me/a.tar").len() % 512, 0);
    pc.quiet("mkdir x; tar -xf a.tar -C x; tar xf b.tgz -C x");
    pc.shows("cat 'x/Documents/a b.txt' x/notes.txt", "space\none\ntwo\nthree\n");
    pc.fails("tar -xkf a.tar -C x", "tar: notes.txt: Something with this name is already there.");
    pc.shows("tar -tvf c.tar.gz | wc -l", "1\n");
    // Names are looked up in the folder after -C.
    pc.quiet("tar -cf d.tar -C Documents 'a b.txt'");
    pc.shows("tar tf d.tar", "a b.txt\n");
    pc.shows("tar xvf a.tar Documents -C /tmp", "Documents\nDocuments/a b.txt\n");
    pc.fails("tar -f a.tar", "tar: Say what to do");
    pc.fails("tar -cxf a.tar", "tar: Say what to do");
    pc.fails("tar -x", "tar: Name the tar file after -f");
    pc.fails("tar -xf", "Put a space and then a name");
    pc.fails("tar -cf e.tar", "Name the files and folders to pack.");
    pc.fails("tar -xf missing.tar", "tar: missing.tar: There is no such file or folder.");
    pc.fails("tar -xf a.tar -C missing/er", "There is no such file or folder.");
    pc.quiet("head -c 900 a.tar > cut.tar");
    pc.fails("tar -xf cut.tar", "tar: The tar file is damaged or cut short.");
}

/// Ctrl+C while packing leaves nothing behind, and the next command can start at once.
#[test]
fn packing_can_be_stopped() {
    let mut pc = pc();
    pc.put("/home/me/big", &vec![7; 300_000]);
    for steps in [1, 3, 10, 50] {
        let terminal = &mut *pc.terminal;
        let mut world =
            World { files: &mut pc.files, system: &mut pc.system, console: &mut terminal.console };
        terminal.shell.run(b"zip a.zip big", &mut world);
        for _ in 0..steps {
            terminal.shell.step(&mut world, 64);
        }
        terminal.shell.stop(&mut world);
        assert!(!pc.exists("/home/me/a.zip"), "{steps}");
    }
    pc.shows("zip a.zip big", "big\n");
    assert!(pc.worst <= crate::shell::OVER, "{}", pc.worst);
}
