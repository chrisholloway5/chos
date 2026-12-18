# Security

**chos is research. Don't rely on it to protect anything yet.** It runs only in a window and in virtual PCs. What it trusts, and the gaps we know of, are in [docs/trust.md](docs/trust.md). How it is meant to work, in full, is in [docs/security.md](docs/security.md).

## Found a hole?

Please **don't** write about it in a public issue. Use the private form: [report a vulnerability](https://github.com/chrisholloway5/chos/security/advisories/new). Only the owner can read it.

It helps to say:

- which part, and which version (the commit)
- what an attacker could do
- how to see it: steps, a test, or a file that triggers it

This is a small project, so we can't promise how fast we answer. Once a hole is fixed, we publish what it was, and name you if you like.

## Which versions get fixes

Only the newest one, on the branch `main`. There is no released version yet.

## What we'd most like to hear about

| Part | For example |
|---|---|
| Boot loader | It starts an OS that nobody signed, an older one than allowed, or from a drive nobody approved. Or it writes to a drive |
| Kernel | A made-up or cancelled handle works. One program reads another's memory |
| File system | A harmful drive crashes it, or makes it write where it should not. Something saved is lost |
| Network and firewall | A packet that gets past the firewall, or crashes the code |
| Set-up and tests | A script that could harm the PC it runs on, or touch a real drive |

Gaps that [trust.md](docs/trust.md) already lists are known. A way to close one is welcome.

## How we look ourselves

- **On GitHub:** secret scanning is on. Set up, but not run yet on 18 December 2026: code scanning with each change and every week, and a search for known holes and mistakes in our scripts with each change and every night.
- **In our tests:** a million random answers from each kind of device, a million damaged OS headers, harmful drives, and bugs put in on purpose to see that the tests notice.

None of this replaces a review by outside experts. There hasn't been one.
