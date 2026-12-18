# Services and scheduled tasks

A service is a program that works in the background, such as the one that prints. This part of chos starts services in the right order, watches them, starts them again when they crash, and stops them in order when the PC shuts down. It also runs tasks at set times and keeps the system log.

**It runs on the desktop now.** The engine in `services/` only decides, with the same answers on the processor and on the GPU, and the desktop carries that out and reports back. The kernel can't run separate programs yet, so a service is one of two things: a part of the desktop, or a line for the Terminal. Memory limits and `allow` are kept but not enforced until the kernel can do that. Restarting chos keeps your services, tasks and accounts. Shutting down erases them, because nothing is saved to a drive until Phase 7.

## One file for each service

```
[service]
name = print-queue
description = Sends documents to printers
program = /system/print-queue
account = print
start = delayed 3m
needs = files, network
ready = signal
restart = on-failure
restart-limit = 3 in 10m
memory = 256M
allow = folder /print read write
```

- **`name`, `program` and `account`** are the only settings you must give. A mistake in a file is reported with its line number, and that file is not used.
- **`allow`** lists everything the service may touch. Once the kernel keeps to it, it gets nothing else.
- **`start`** is `startup`, `delayed`, `demand` (only when asked), `used` (when something first uses its port or channel) or `disabled` (never). A service that you disable while it runs goes on until it stops.
- **`needs`** must be ready first. `wants` is nice to have, `after` only sets the order, and `conflicts` never run at the same time. Services that need each other in a circle are refused.

A task begins with `[task]` and has a `when`: `once 2026-12-24 18:00`, `every 15m`, `daily 02:30`, `weekly mon,thu 09:00`, `monthly 31 04:00`, `startup` or `event name`. It runs its own `program`, or starts a service with `service = name`. `missed = run` makes up for a run that was due while the PC was off.

## What runs today

| Name | What it does | Without it |
|---|---|---|
| `notifications` | Shows messages from programs | They are not shown, and a short note says so |
| `alerts` | Tells you when a service or task fails | Failures are only in the log |
| `search` | Finds your files in the start menu | The start menu finds only programs |
| `reminders` | Lets alarms, the timer and reminders of the calendar go off | None of them goes off, and Clock and Calendar say so |
| `log-file` | Copies the log to a text file | The log is only in memory |
| `start-up` | Opens the programs you chose, once | Nothing opens by itself |
| `recycle-bin`, a task | Deletes what has been in the Recycle Bin for 30 days | It stays there |
| `temporary-files`, a task | Deletes old files in `/tmp` | They stay there |

Five programs show and change all this: Services, System Log, Scheduled Tasks, Start-up Programs, and Users and Permissions. Their buttons run the same commands as you can type. To make your own service or task in the Terminal:

```
sc create greet binpath= "echo hello >> diary.txt" start= auto
schtasks /create /tn tea /tr "notify Tea is ready" /sc daily /st 16:00
```

- Commands of services and tasks run one after another, not at the same time. One that never ends is stopped.
- There are accounts and groups, but no passwords and no signing in. They keep people out of each other's files by mistake, not on purpose.

## When something goes wrong

- A service that fails is started again, with a longer wait each time. After too many tries (5 in 10 minutes, unless its file says otherwise) it stays off, and `systemctl status` says why. A task can't start it either until that time has passed, but you can.
- Only the services that need it stop with it. Everything else goes on.
- At shutdown, everything is asked to stop, in the opposite order. Whatever is too slow is ended, so one service can't keep the PC on.
- The log has room for 1,024 messages. A service that floods it pushes out its own messages first.

## Compared with Windows and Linux

| | Windows | Linux | chos |
|---|---|---|---|
| Background programs | Services | systemd services | `[service]` file |
| Starts by itself | Automatic | enabled | `startup` |
| Only when asked | Manual | disabled | `demand` |
| Never | Disabled | masked | `disabled` |
| Starts when first used | Trigger start | socket unit | `used` |
| Timed jobs | Task Scheduler | timers, cron | `[task]` file |
| Log | Event Viewer | journal | system log |
| Commands | `sc`, `net`, `schtasks` | `systemctl`, `journalctl`, `crontab` | The common forms of all six |
| Who can control it | Administrators | root | Only a program given that permission, for one service or for all |

## Good to know

- There is room for 64 services and 32 tasks, and each task has one `when`.
- Files from Windows or systemd can't be used as they are.
- A command takes one name at a time. If it doesn't understand all of a line, it does nothing and says so.
- `crontab` only shows tasks. To add one, install a file.
- The name `system` is taken: chos uses it for its own messages in the log.

The code is in [`services/`](../services/src).
