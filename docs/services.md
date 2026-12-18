# Services and scheduled tasks

A service is a program that works in the background, such as the one that prints. This part of chos starts services in the right order, watches them, starts them again when they crash, and stops them in order when the PC shuts down. It also runs tasks at set times and keeps the system log.

**It doesn't run anything yet.** This part only decides. It is built and tested, and gives the same answers on the processor and on the GPU. The kernel still has to carry out what it decides: start and stop programs, and hold them to their limits. Nothing is saved to a drive until Phase 7.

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
- **`allow`** lists everything the service may touch. It gets nothing else.
- **`start`** is `startup`, `delayed`, `demand` (only when asked), `used` (when something first uses its port or channel) or `disabled` (never). A service that you disable while it runs goes on until it stops.
- **`needs`** must be ready first. `wants` is nice to have, `after` only sets the order, and `conflicts` never run at the same time. Services that need each other in a circle are refused.

A task begins with `[task]` and has a `when`: `once 2026-12-24 18:00`, `every 15m`, `daily 02:30`, `weekly mon,thu 09:00`, `monthly 31 04:00`, `startup` or `event name`. It runs its own `program`, or starts a service with `service = name`. `missed = run` makes up for a run that was due while the PC was off.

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
