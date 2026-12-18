# Default programs

What comes with chos, so it is useful from the first start. A program is ticked only once it works and has passed its tests.

## First set

- [x] **Files**, with a Recycle Bin
- [x] **Terminal**, taking both Windows and Linux commands
- [x] **Text editor**
- [x] **Settings**
- [x] **Task Manager**
- [x] **Calculator**
- [x] **About this PC**

## Second set

None of these needs hardware we can't reach yet.

- [x] **Security**: the firewall's rules, its log, its question and a "would this be allowed?" check. It protects nothing until a network card works, and says so at the top. What each program may do with files or the camera is not there yet
- [ ] **Paint**
- [ ] **Photos**
- [ ] **Clock**: world clock, alarms, timer and stopwatch
- [ ] **Calendar**
- [ ] **Sticky notes**
- [ ] **Screenshot tool**
- [ ] **Character map**
- [ ] **Magnifier** and **on-screen keyboard**
- [ ] **Two games**: a card game and a mine-finding game

## Adding one

Each program of the second set has a number, a name, an icon and a file of its own in `desktop/src/apps`, and stays hidden until it works. The top of `desktop/src/apps/mod.rs` says what to do, step by step. All of them share:

| Part | Where |
|---|---|
| Buttons, tabs, switches, check boxes, sliders, number boxes, drop-downs and tables | `control.rs`, and `settings.rs` to copy from |
| Words for every control, for a screen reader. `describe` in the Terminal shows them | The same list that finds clicks and moves the Tab key |
| Pictures up to 3840 × 2160, eight at a time, and `.bmp` files | `pictures.rs` |
| Notifications, windows that stay on top, and being woken after a while | `notify`, `keep_on_top` and `wake_in` |

More programs cost little. This was measured on 18 December 2026, with copies of the seven real programs in all the empty places:

| | 7 programs | 30 programs |
|---|---|---|
| Compile the GPU half | 2 min | 4 min 30 s |
| Translate it for the graphics card, once for each build | 6 s | 6 s |
| One frame, 2560 × 1440 with 7 windows | 1.7 ms | 2.0 ms |

All files, also pictures, are kept in 128 MB of graphics memory until chos shuts down. One can be as large as that memory.

## System tools

The ones Windows keeps under "Windows Tools", and what Linux users do from the command line. One program does each job for both.

| Tool | In Windows | In Linux | When |
|---|---|---|---|
| Task Manager | Task Manager | `top`, `ps`, `kill` | First set |
| Terminal | Command Prompt, PowerShell | a shell | First set |
| Run box | Win+R | Alt+F2 | Second set |
| Services | Services | `systemctl` | Second set |
| System log | Event Viewer | `journalctl` | Second set |
| System information | System Information | `uname`, `lscpu` | Works |
| Performance graphs | Resource Monitor, Performance Monitor | `htop`, `vmstat` | Works |
| Start-up programs | Task Manager, Start-up tab | autostart | Second set |
| Scheduled tasks | Task Scheduler | `cron`, timers | Second set |
| Users and permissions | Computer Management | `useradd`, `chmod` | Second set |
| Settings editor | Registry Editor | `gsettings`, `/etc` | Works |
| Storage use and clean-up | Disk Clean-up | `du`, `df` | Works |
| ZIP files | File Explorer | `zip`, `tar` | Second set |
| Firewall | Windows Firewall | `ufw`, `nft` | Rules and tries work, real traffic in Phase 6 |
| Network tools | `ipconfig`, `ping`, `netstat` | `ip`, `ping`, `ss` | Phase 6 |
| Disk manager, check and repair | Disk Management, `chkdsk` | `fdisk`, `fsck` | Phase 6 |
| Device manager | Device Manager | `lsusb`, `lspci` | Phase 6 |
| Memory test | Memory Diagnostic | `memtest` | Phase 7 |
| Recovery and backup | Recovery Drive, File History | `rsync`, snapshots | Phase 7 |
| Install and remove programs | Installed apps, `winget` | `apt`, `dnf` | Phase 8 |
| Remote control | Remote Desktop | `ssh`, VNC | After Phase 9 |

"Settings editor" is one plain, searchable list of every setting, with undo. Windows hides these in the registry, and Linux spreads them over hundreds of files. Ours changes the same data as Settings and writes every changed setting to one plain text file, which can also be edited by hand.

System information and Performance show only what was measured. The host program reads the processor, the memory and the graphics card once a second and sends the numbers in. What it can't read stays "Not known", and the graph has a gap there.

In the Terminal, `firewall` does what the Security program does. `ufw` works too.

## Need real hardware first

| Program | Waits for |
|---|---|
| Network settings, and the firewall blocking real traffic | Network, Phase 6 |
| USB drives | USB, Phase 6 |
| Music player, sound recorder, screen reader | Sound, Phase 6 |
| Updates | Phase 7 |
| Camera, printing, Bluetooth, Wi-Fi | No phase yet |

## Existing programs, in Phase 8

Writing our own would take years, and good free ones exist. They run in the program runner and open like any other program.

| Job | Likely choice |
|---|---|
| Web browser | Firefox |
| Email | Thunderbird |
| Documents, spreadsheets and slides | LibreOffice |
| Video | VLC |
| Antivirus scanning | ClamAV |
| App store | Ours, offering Linux and Windows programs |
