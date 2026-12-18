# How the project is set up on GitHub

What is switched on, what each check does, and what to do when one fails. Set up on 18 December 2026.

## The checks

They are in [`.github/workflows`](../.github/workflows), and the results under [Actions](https://github.com/chrisholloway5/chos/actions). **GitHub's computers have no graphics card,** so `./check.sh` on a PC with one is still needed.

| Check | Runs | What it does |
|---|---|---|
| **Check** | Each change | Nine groups side by side: parts, desktop, kernel, files, loader, drives, usb, sound and network. "All checks" passes only if every one does |
| **Long random tests** | Every night | The kernel, the file system and the network for longer, and 100 starts of the loader. **After 60 days without any activity here, GitHub switches off everything that runs by the clock.** Switch it on again under Actions |
| **Security** | Each change, and every night | Passwords in the whole history, known holes and licences in code we use, mistakes in our scripts. The check fails if a pull request brings in code with a known hole. |
| **Scorecard** | Each change to `main`, and every week | Compares the project with the advice of the Open Source Security Foundation |
| **CodeQL** | Each change, and every week | GitHub's own search for holes in the code |

Each group can be run on your own PC too: `tools/check-github.sh kernel`, for example. The security check is `tools/check-security.sh get`, then `tools/check-security.sh`.

## When a check fails

| What failed | What to do |
|---|---|
| **A group in Check, or a long test** | Open it and read the last lines. The virtual PCs in the USB test get a second try, because GitHub's computers are sometimes too slow for sound without gaps. The log says when that happened. Most random tests print a number (seed) that repeats the failure. The 100 starts of the loader don't |
| **Passwords and keys** | Make the password useless where it was issued. Then remove it |
| **Known holes** | Change to a version without it. If there is none, read whether it touches us. An exception goes in [`deny.toml`](../deny.toml) with the reason |
| **Licences** | Read the new one. Add it to `deny.toml` only if it lets us do what we need |
| **Scripts** | The message has a number, such as SC2086. Its page explains it |
| **Nothing starts at all** | Look for a message about billing at the top of the run. Only the owner can solve that, under [Billing](https://github.com/settings/billing) |

## Security features

| Feature | State | What it does |
|---|---|---|
| [Security policy](../SECURITY.md) | On | Says how to report a hole |
| Private vulnerability reporting | On | A form that only the owner can read |
| Security advisories | On | Where a hole is fixed out of sight, then published |
| Dependabot alerts | On | Warns about known holes in code we use |
| Dependabot security updates | On | Suggests the fix by itself |
| Dependabot version updates | On | Suggests newer versions once a month, when they are at least 14 days old. Leaves NVIDIA's `cuda-` packages alone |
| Secret scanning | On | Looks for passwords and keys of known services |
| Push protection | On | Refuses an upload that holds one |
| Code scanning | On | Shows what CodeQL and Scorecard find. What we judged to be harmless is closed, with the reason. Some of Scorecard's points stay open because we can't or won't change them yet: the project is new, has one owner and no licence, and the tool that made our font file uses a package (`ttf-parser`) that nobody maintains any more. That package is not part of chos |
| Immutable releases | On | A published version can't be changed afterwards |

**Not available to us:** checking whether a found password still works, and searching for passwords of unknown kinds. GitHub keeps both for paying organisations. Our own scan covers part of the second.

## Rules

| Rule | Why |
|---|---|
| Nobody can delete `main` or replace its history | What was published stays as it was |
| A change reaches `main` only after "All checks" and the security scan have passed for it | Nothing broken or unsafe slips in. They can't test the graphics card, so `./check.sh` on our PC still comes first |
| Version tags (`v…`) can't be moved or deleted | A version always means the same code |
| Actions may only come from GitHub itself, plus Scorecard | Less code of others that could be tampered with |
| Each action is named by its exact hash | A changed action is not used by accident. **One gap:** Scorecard's action fetches its program by version number, not by hash |
| Checks can only read, unless one says otherwise | A hacked check can't change the project |
| Checks for pull requests of people from outside wait for the owner's approval | Nobody can run code on our account unasked |
| **No computer of ours is connected to Actions** | This project is public, so a stranger's pull request could then run on it. [GitHub advises against it too](https://docs.github.com/en/actions/reference/security/secure-use#hardening-for-self-hosted-runners) |

## Where things go

- **[Issues](https://github.com/chrisholloway5/chos/issues):** something is wrong, or an idea. There is a form for each, and labels for each part of chos.
- **[Milestones](https://github.com/chrisholloway5/chos/milestones):** one for each phase of the [roadmap](../roadmap.md) that is still ahead.
- **Sponsor button:** set in [`FUNDING.yml`](../.github/FUNDING.yml). It shows up once the owner has signed up for [GitHub Sponsors](https://github.com/sponsors).
- **[Discussions](https://github.com/chrisholloway5/chos/discussions):** questions.
- **[Security](https://github.com/chrisholloway5/chos/security):** everything above, with its results.

## Only the owner can do this

- **The GitHub account.** Whoever gets into it can change everything here, so everyone with write access must use two-step sign-in.
- **Billing.** If the account is locked, no check runs, although they cost nothing for a public project.
- **A licence.** Until there is one, others may read the code but not use it.
