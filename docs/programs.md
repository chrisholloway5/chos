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

- [ ] **Security**: the firewall, and what each program is allowed to do
- [ ] **Paint**
- [ ] **Photos**
- [ ] **Clock**: world clock, alarms, timer and stopwatch
- [ ] **Calendar**
- [ ] **Sticky notes**
- [ ] **Screenshot tool**
- [ ] **Character map**
- [ ] **Magnifier** and **on-screen keyboard**
- [ ] **Two games**: a card game and a mine-finding game

## System tools

The ones Windows keeps under "Windows Tools", and what Linux users do from the command line. One program does each job for both.

| Tool | In Windows | In Linux | When |
|---|---|---|---|
| Task Manager | Task Manager | `top`, `ps`, `kill` | First set |
| Terminal | Command Prompt, PowerShell | a shell | First set |
| Run box | Win+R | Alt+F2 | Second set |
| Services | Services | `systemctl` | Second set |
| System log | Event Viewer | `journalctl` | Second set |
| System information | System Information | `uname`, `lscpu` | Second set |
| Performance graphs | Resource Monitor, Performance Monitor | `htop`, `vmstat` | Second set |
| Start-up programs | Task Manager, Start-up tab | autostart | Second set |
| Scheduled tasks | Task Scheduler | `cron`, timers | Second set |
| Users and permissions | Computer Management | `useradd`, `chmod` | Second set |
| Settings editor | Registry Editor | `gsettings`, `/etc` | Second set |
| Storage use and clean-up | Disk Clean-up | `du`, `df` | Second set |
| ZIP files | File Explorer | `zip`, `tar` | Second set |
| Firewall | Windows Firewall | `ufw`, `nft` | Second set |
| Network tools | `ipconfig`, `ping`, `netstat` | `ip`, `ping`, `ss` | Phase 6 |
| Disk manager, check and repair | Disk Management, `chkdsk` | `fdisk`, `fsck` | Phase 6 |
| Device manager | Device Manager | `lsusb`, `lspci` | Phase 6 |
| Memory test | Memory Diagnostic | `memtest` | Phase 7 |
| Recovery and backup | Recovery Drive, File History | `rsync`, snapshots | Phase 7 |
| Install and remove programs | Installed apps, `winget` | `apt`, `dnf` | Phase 8 |
| Remote control | Remote Desktop | `ssh`, VNC | After Phase 9 |

"Settings editor" is one plain, searchable list of every setting, with undo. Windows hides these in the registry, and Linux spreads them over hundreds of files.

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
