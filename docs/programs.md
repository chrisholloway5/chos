# Default programs

What comes with chos, so it is useful from the first start. A program is ticked only once it works and has passed its tests. What people still miss in them is in [what is still missing](missing.md).

![Calendar, Clock, a sticky note and Calculator](images/programs-everyday.png)

*Calendar, Clock, a sticky note and Calculator. All pictures on this page were drawn by the graphics card.*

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
- [x] **Paint**
- [x] **Photos**
- [x] **Clock**: world clock, alarms, timer and stopwatch
- [x] **Calendar**
- [x] **Sticky notes**
- [x] **Screenshot tool**
- [x] **Character map**
- [x] **Magnifier** and **on-screen keyboard**
- [x] **Two games**: a card game and a mine-finding game

They work together. A screenshot goes to Paint with one click, and its file opens in Photos or goes into a ZIP file from the right-click menu. Alarms, the timer and reminders are the work of one service, `reminders`, so they are in the system log, and stopping it stops them. Settings, the Settings editor and the text file behind them always show the same.

![A screenshot changed in Paint, its file in Files, and the same picture in Photos](images/programs-pictures.png)

*A screenshot changed in Paint, its file in Files, and the same picture in Photos.*

## Adding one

Each program of the second set has a number, a name, an icon and a file of its own in `desktop/src/apps`, and stays hidden until it works. The top of `desktop/src/apps/mod.rs` says what to do, step by step. All of them share:

| Part | Where |
|---|---|
| Buttons, tabs, switches, check boxes, sliders, number boxes, drop-downs and tables | `control.rs`, and `settings.rs` to copy from |
| Rows of tools, tabs, boxes for one setting, text boxes and lists with columns | `toolbar.rs`, `tile.rs`, `form.rs`, `table.rs` |
| Words for every control, for a screen reader. `describe` in the Terminal shows them | The same list that finds clicks and moves the Tab key |
| Pictures up to 3840 × 2160, sixteen at a time, and `.png` and `.bmp` files | `pictures.rs`, `png.rs` |
| Notifications, windows that stay on top, and being woken after a while | `notify`, `keep_on_top` and `wake_in` |

More programs cost little. The first column was measured on 18 December 2026 with the first seven, the second on the same day with all thirty:

| | 7 programs | 30 programs |
|---|---|---|
| Compile the GPU half | 2 min | 2 min 15 s to 3 min 50 s, depending on what else the PC does |
| Translate it for the graphics card, once for each build | 6 s | 15 s |
| Open the desktop after that | Not measured | 0.8 s, with its first picture |
| One frame, 2560 × 1440 with 7 windows | 1.7 ms | 1.8 ms |
| Longest single run on the graphics card in all the tests | Not measured | About 15 ms, for one change to a line of 256 KB. More while another program uses the card |

The frame time depends on NVIDIA's compiler half being allowed to improve the program. It once stopped doing that without an error, and a frame took 7 ms. `tools/gpu-llc.sh` now does that step itself, and the test fails if a frame takes more than 4 ms.

All files, also pictures, are kept in 128 MB of graphics memory until chos shuts down. One can be as large as that memory.

## System tools

The ones Windows keeps under "Windows Tools", and what Linux users do from the command line. One program does each job for both.

| Tool | In Windows | In Linux | When |
|---|---|---|---|
| Task Manager | Task Manager | `top`, `ps`, `kill` | First set |
| Terminal | Command Prompt, PowerShell | a shell | First set |
| Run box | Win+R | Alt+F2 | Done |
| Services | Services | `systemctl` | Done |
| System log | Event Viewer | `journalctl` | Done |
| System information | System Information | `uname`, `lscpu` | Done |
| Performance graphs | Resource Monitor, Performance Monitor | `htop`, `vmstat` | Done |
| Start-up programs | Task Manager, Start-up tab | autostart | Done |
| Scheduled tasks | Task Scheduler | `cron`, timers | Done |
| Users and permissions | Computer Management | `useradd`, `chmod` | Done |
| Settings editor | Registry Editor | `gsettings`, `/etc` | Done |
| Storage use and clean-up | Disk Clean-up | `du`, `df` | Done |
| ZIP files | File Explorer | `zip`, `unzip`, `tar` | Done |
| Firewall | Windows Firewall | `ufw`, `nft` | Rules and tries work, real traffic in Phase 6 |
| Network tools | `ipconfig`, `ping`, `netstat` | `ip`, `ping`, `ss` | Phase 6 |
| Disk manager, check and repair | Disk Management, `chkdsk` | `fdisk`, `fsck` | Phase 6 |
| Device manager | Device Manager | `lsusb`, `lspci` | Phase 6 |
| Memory test | Memory Diagnostic | `memtest` | Phase 7 |
| Recovery and backup | Recovery Drive, File History | `rsync`, snapshots | Phase 7 |
| Install and remove programs | Installed apps, `winget` | `apt`, `dnf` | Phase 8 |
| Remote control | Remote Desktop | `ssh`, VNC | After Phase 9 |

![Services, the system log, and a Terminal that restarts a service](images/programs-system.png)

*Services, the system log, and a Terminal that restarts one of the services.*

"Settings editor" is one plain, searchable list of every setting, with undo. Windows hides these in the registry, and Linux spreads them over hundreds of files. Ours changes the same data as Settings and writes every changed setting to one plain text file, which can also be edited by hand.

System information and Performance show only what was measured. The host program reads the processor, the memory and the graphics card once a second and sends the numbers in. What it can't read stays "Not known", and the graph has a gap there.

In the Terminal, `firewall` does what the Security program does. `ufw` works too. Changes and practising need an administrator, in the Terminal and in the window. Anybody may check what would be allowed.

![The Settings editor, and Security trying out a connection](images/programs-safety.png)

*The Settings editor, and Security saying what would happen to a connection.*

## Known gaps

- Nobody has used the desktop for a day of real work. Scripts did the clicking and typing in all the tests.
- Windows keeps some keys for itself while chos is a window, such as Print Screen and most with the Windows key.
- A 4K `.png` made by another program takes about 12 seconds to open.
- ZIP files over 4 GB, and those with a password, can't be opened.
- `journalctl` shows the whole log to every account.
- The size of a folder in Storage includes folders that are closed to you.
- A question about the firewall that comes from a scheduled command says it comes from the Terminal.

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
