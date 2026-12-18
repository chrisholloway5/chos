# What we had forgotten

A complete OS needs these too. On 18 December 2026 none of them was planned, or only part was. Most features that just lack a phase are in [features.md](features.md#features-with-no-phase-yet), and ideas already adopted are in [best-of.md](best-of.md). Only the random numbers are built since then. The phases come from the [roadmap](../roadmap.md), and placing things in them is only a suggestion.

## The five that matter most

1. **The program that runs virtual PCs.** Your Windows and Linux programs, work networks and [borrowed drivers](hardware.md) all need one. Phase 5 removes Linux, and nothing replaces that job. **Decide** before Phase 5: write a small one, or adapt an open one such as Xen. Xen [needs a full system beside it, typically Linux](https://handbook.xenproject.org/users/introduction.html), so it would bring one back. Whatever we pick has full control of the PC, so [trust.md](trust.md) must list it.
2. **Electricity, heat and noise.** Our kernel never stops, even when you aren't using the PC, so the card may never rest. It can draw [up to 600 W](https://www.nvidia.com/en-us/products/workstations/professional-desktop-gpus/rtx-pro-6000/). **Measure** in Phase 3, and set a limit it must pass. If it fails, the kernel has to learn to rest, which changes its design.
3. **Who holds the signing keys.** Each chos image will carry two signatures. Anyone who steals the keys can take over every chos PC, and losing them ends updates. **Decide** before the loader starts checking signatures: where the keys live, who has the spare, how to replace a stolen one, and how to stop someone putting back an old signed version with a known hole.
4. **Who fixes security holes, and how fast.** chos will also ship other people's work, such as Linux, Samba, Wine and a browser, and they need fixes often. Where to report a hole is settled: [SECURITY.md](../SECURITY.md). **Decide** before anyone else uses chos: how many days a fix may take, and how long a version is supported.
5. **Random numbers. Built** in the kernel, but not yet connected to the security chip. Passwords, encryption and secure websites all depend on numbers nobody can guess. **Build** from Phase 2: the processor and, on the real PC, its security chip (TPM) supply them, and the kernel hands them out. Never rely on one source: AMD found that processors of your generation could [return zeros instead](https://www.amd.com/en/resources/product-security/bulletin/amd-sb-7055.html). The fix came out in November 2025, in newer firmware. chos must check that a PC has it. After a restart from saved state, the generator [must not repeat itself](https://uapi-group.org/specifications/specs/vmgenid/).

## Decide early

| What | Why it matters | Do | Phase |
|---|---|---|---|
| **Getting back into Windows** | If BitLocker encrypts your drives, [changing the start-up settings](https://learn.microsoft.com/en-us/windows/security/operating-system-security/data-protection/bitlocker/recovery-overview) can make Windows ask for a 48-digit key. Without it, your files are locked. | You: check just before Phase 3. If it is on, save the key somewhere other than this PC | 3 |
| **A full drive** | You must still be able to log in and delete files | Build. Keep some space back, and set a limit per person | 6 |
| **A lost password** | With encryption, a forgotten password can mean lost files | Build. Recovery code at set-up, main key held by the TPM | 6 |
| **A stolen PC** | Only an encrypted, locked drive helps | Decide: is encryption always on? We suggest yes | 6 |
| **Accessible set-up, login and recovery** | A blind person must be able to install, log in and repair, not only use the desktop | Build | 6, 7 |
| **Letters on screen** | Fonts, and joining letters correctly in Arabic or Hindi | Take the [Noto fonts](https://notofonts.github.io/). Follow [HarfBuzz](https://harfbuzz.github.io/) for joining | 9 |
| **A promise to program makers** | Programs break if system calls change | Decide how long an old call keeps working | 4 |
| **Privacy rules** | People must know what leaves the PC | Decide. We suggest nothing, unless you press Send | 5 |
| **The name** | A US laboratory already has Linux software called [CHOS](https://www.osti.gov/biblio/code-76192) | Decide, after a proper trademark search | Before sharing |
| **Licences of everything inside** | Linux must come with its source code, and firmware has its own terms | Build a list that is checked on every build | 1, then always |
| **Laws for OS makers** | See below | Ask a lawyer | Before sharing |

**Two laws we found** (this is not legal advice):

- California will require an OS to [ask the user's age at set-up](https://www.kelleydrye.com/viewpoints/blogs/ad-law-access/faq-digital-age-assurance-act-california-youth-safety-on-the-internet) from 1 January 2027. A later change [exempts open source systems](https://www.freshfields.com/en/our-thinking/blogs/a-fresh-take/a-governors-dozen-13-bills-addressing-artificial-intelligence-online-youth-sa-102o1a6), lawyers report.
- The EU's Cyber Resilience Act [names operating systems](https://prighter.com/resources/laws/cyber-resilience-act/articles/annex-iii). Free, open source software that [makes no money](https://digital-strategy.ec.europa.eu/en/policies/cra-open-source) is outside it. The duty to report security holes [started on 11 September 2026, and the main duties start on 11 December 2027](https://commission.europa.eu/news-and-media/news/safer-and-more-secure-digital-products-2026-09-11_en).

So whether chos is open source, and whether you sell it, changes your duties. Other countries may have their own rules, including on sharing encryption. We haven't checked them.

## Needed before you rely on chos

| What | Why it matters | Do | Phase |
|---|---|---|---|
| **Looking after the processor** | Start-up fixes (microcode), temperatures, fans, your liquid cooler, the power button and idling. The firmware describes these through ACPI | Take AMD's fixes, which [may be passed on](https://gitlab.com/kernel-firmware/linux-firmware/-/raw/main/LICENSES/LICENSE.amd-ucode). Build the rest | 5 |
| **Fault records** | After a freeze, we need to know why. Records can contain passwords | Build. Keep them on the PC, and remove secrets before sending | 5 |
| **Running out of memory** | Something must give way, and it shouldn't be your unsaved work | Build. Warn, pause, then close in a clear order | 4 |
| **Sharing drives and network fairly** | One big copy shouldn't slow everything else | Build | 6 |
| **The right time** | Website security fails if the clock is wrong. Windows and Linux also [store it differently](https://itsfoss.com/wrong-time-dual-boot/) | Build, with [signed network time](https://datatracker.ietf.org/doc/html/rfc8915). Read the clock the Windows way | 6 |
| **Trusted website list** | Tells a real bank from a fake one | Take [Mozilla's](https://www.ccadb.org/), and keep it updated | 6 |
| **A dying drive** | Drives often give signs first | Build. Warn in plain words and offer a backup | 6 |
| **First start-up** | Language, keyboard, network, account, recovery code | Build, in five screens or fewer | 7 |
| **Removing chos** | People try it only if they can leave | Build. Copy files out, then clear only chos's own drive | 7 |
| **A place to download from** | Updates need a server, and someone to pay for it | Decide | 7 |
| **Testing on many PCs** | Working on yours proves little about others | Decide: two or three different PCs, then volunteers | 7 |
| **Firmware updates** for the board and drives | Some holes can only be fixed there | Decide. Until then, use Windows. Linux has [fwupd](https://fwupd.org/) | After 9 |

## Everyday life

| What | Why it matters | Do | Phase |
|---|---|---|---|
| **Moving in from Windows** | Files, bookmarks and email should come with you | Build. Only reads the Windows drive, and lists what it couldn't move | 8 |
| **The path to the printer** | Preview, queue and a clear "out of paper" | Build the screens. Take Linux's printing system for the rest | 8 |
| **Video formats** | Some H.264 patents [still apply](https://meta.wikimedia.org/wiki/Have_the_patents_for_H.264_MPEG-4_AVC_expired_yet%3F) in places | Decide. Prefer free formats such as AV1. [Cisco offers H.264](https://www.openh264.org/) free | 8 |
| **Getting help** | Your internet may be what's broken | Build help that works offline, and a report you can read before sending. Decide who answers | 9 |
| **Guests** | Lending the PC shouldn't show your files | Build. An account that empties itself | 9 |
| **Travelling** | Hotel sign-in pages, time zones, flight mode, costly data | Build | 9 |
| **True colours** | Photos look wrong if each screen differs | Build, using colour profiles | After 9 |

## For developers and businesses

| What | Why it matters | Do | Phase |
|---|---|---|---|
| **Public bug list, and rules for helpers** | Outside help needs somewhere to go | **Done:** [Issues](https://github.com/chrisholloway5/chos/issues) and [CONTRIBUTING.md](../CONTRIBUTING.md) | Done |
| **Many PCs at once** | Set-up without clicking, one place for rules, a record of who did what | Build | After 10 |
| **If you or Claude stop** | Users would be stranded | Decide who could take over | Before sharing |
