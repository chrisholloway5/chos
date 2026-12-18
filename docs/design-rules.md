# Design rules: the best of both, as one system

chos should feel like one system, not Windows and Linux side by side. Anyone adding to it follows this page.

## The rules

1. **One tool for each job.** Never a Windows version and a Linux version of the same thing.
2. **Everything can be done both ways:** by clicking, and by typing a command. Both use the same code underneath.
3. **Either habit works.** A Windows user and a Linux user can each do what they already know.
4. **Take the better idea, leave its baggage.** If neither is good, design our own.
5. **Plain words everywhere.** Errors say what happened and what to do next.
6. **Nothing fake.** If it doesn't work yet, it isn't shown.

## What we take, and from where

| Area | From Windows | From Linux | What we leave behind |
|---|---|---|---|
| Desktop | Taskbar, start menu, snapping, Alt+Tab | Themes and real choice | Adverts, web results in search, two settings apps |
| Files | File Explorer, Recycle Bin, drive names people know | One tree with everything in it | Locked files that can't be deleted, the 260-letter path limit |
| Paths | `C:\Users\me` is accepted | `/home/me` is what is really stored | Two different places for one file |
| File names | Capitals are kept, but `Notes` and `notes` are the same file | Letters from any language | Names that work in one system and break in the other |
| Command line | `dir`, `copy`, `ipconfig` | `ls`, pipes, scripts | Cryptic errors |
| Settings | One place to click | Plain text, easy to copy and back up | The registry, and hundreds of different file formats |
| Services | A window that lists them all | Start order, limits and restarts, as in systemd | Services that run with full power |
| Drivers | Found and matched for you, with roll-back | Most included from the start | Drivers inside the kernel, where one fault stops the PC |
| Updates | Arrive by themselves | One update for everything, no forced restart | Restarts while you are working |
| Programs | Double-click to install | One trusted store and one command | Installers that can change anything |
| Permissions | Clear prompts | Owner and group on every file | One administrator who can do everything |
| Work networks | Active Directory, Entra ID, Group Policy | Samba and Kerberos, open to all | Needing one to use the PC |
| Faults | Readable error codes | Full logs | The blue screen, and logs only experts can read |

## When the two disagree

- **What you see** follows Windows.
- **How it works underneath** follows Linux.
- **Security** follows neither if both are weak: a program gets only what it has been given.
- **Shortcuts:** the Windows ones win, and Terminal adds the Linux ones.
