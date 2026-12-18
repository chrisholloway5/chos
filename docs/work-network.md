# Work networks: Active Directory and shared folders

This is a design. **None of it is built, and no domain has been joined.** The **runner** is the small Linux virtual machine (VM) on the processor that runs your programs. **Samba**, free file-sharing software, gets a VM of its own.

**Words:** Kerberos proves who you are, using sealed tickets. LDAP reads the company address book. SMB is Windows file sharing, and NFS is the Linux kind. A handle is a chos permission.

## Two different Microsoft systems

| | Active Directory (AD) | Microsoft Entra ID |
|---|---|---|
| Where | A company server | Microsoft's cloud |
| Speaks | [Kerberos and LDAP](https://learn.microsoft.com/entra/fundamentals/compare) | [Web sign-in, managed by Intune](https://learn.microsoft.com/entra/identity/domain-services/compare-identity-solutions) |
| Other systems | Yes, with [Samba](https://wiki.samba.org/index.php/Setting_up_Samba_as_a_Domain_Member) | Only [listed Windows, macOS, Ubuntu and Red Hat versions](https://learn.microsoft.com/entra/identity/devices/concept-directory-join) |
| chos | **Realistic** | **Signing in may be possible, unofficially.** See below |

Intune on Linux checks for [allowed distributions](https://learn.microsoft.com/intune/device-security/compliance/ref-linux-settings). chos is not one, and will never claim to be. Companies that demand a compliant device will [block it](https://learn.microsoft.com/intune/fundamentals/platform-guide-linux). Microsoft's Linux sign-in also supports only [physical or Hyper-V machines](https://learn.microsoft.com/entra/identity/devices/sso-linux), so Ubuntu in our runner is not a supported way round.

**A possible way in to Entra ID.** Microsoft's own tools won't run on chos, but [Himmelblau](https://github.com/himmelblau-idm/himmelblau), an open project sponsored by SUSE, signs Linux in to Entra ID. Version 4.0.11 came out on 8 December 2026. It could run in its own VM, as Samba does. We have not tested it, and three things are open:

- chos must be able to check the sign-in itself, or a hacked VM could let anyone in. That needs its own design.
- It can also report a PC to Intune as meeting company rules. From our VM, that report would describe the VM and not chos, so we won't use it to get past a company's checks.
- Testing needs a real Microsoft account, because Entra ID can't be copied into a lab.

## The design: chos checks, Samba does the heavy work

**Writing it all ourselves** is too much security code to get wrong. **Letting Samba decide** who logs in means whoever breaks into its VM could log in as anyone. So chos checks logins itself, and Samba does the rest.

**Logging in**

1. Only chos sees your password. It makes the [Kerberos key](https://www.rfc-editor.org/rfc/rfc3962), refuses weak settings and wipes the password.
2. The Samba VM finds the company's login server (the domain controller) and passes sealed messages. It cannot open them, but could [guess a weak password from them](https://www.rfc-editor.org/rfc/rfc6113#section-5.4).
3. chos checks that the reply [answers its own question](https://www.rfc-editor.org/rfc/rfc4120#section-3.1.5). A fake server and a fake user could still work together, so chos also asks for a ticket to this PC, sealed with a key only chos and the domain have.
4. The ticket holds the [user's and groups' ID numbers](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-pac/69e86ccc-85e3-41b9-b514-7d969cd0ed73). chos looks them up in a table you control and gives handles for exactly those rights. Unknown groups give nothing. Logging out cancels every handle.

**Two computer accounts.** Anyone holding a computer's key can [forge tickets to it](https://attack.mitre.org/techniques/T1558/002/). Samba needs a key to share files, so it gets a separate account. The login key never leaves chos. Samba's usual way to join asks for an [administrator's password](https://wiki.samba.org/index.php/Setting_up_Samba_as_a_Domain_Member). A hacked VM could keep it, so IT creates both accounts first, with starter passwords you type into chos. chos [changes the login one](https://www.rfc-editor.org/rfc/rfc3244) and passes on only the other.

| Secret | Kept where |
|---|---|
| Password | chos, for a moment |
| Main ticket ([usually 10 hours](https://learn.microsoft.com/windows/win32/adschema/a-maxticketage)) | chos memory, never in saved copies or crash reports |
| Login key, offline login hash | chos, encrypted, but a stolen drive could be attacked |
| File-sharing key, tickets | The Samba VM. Joining this way and giving it only these are not tested yet |
| Home sharing passwords | The Samba VM. Never use your login password there. chos makes its own |

The boot loader, helper and NVIDIA firmware could read these in video memory. [We already trust them](trust.md).

**If the Samba VM is hacked**, it cannot log in as you or read your password, but a weak one could be guessed. Kerberos [armoring](https://www.rfc-editor.org/rfc/rfc6113#section-5.4) closes that gap, and comes later. It can also read and change files on shares you use or offer, keep using those servers until its tickets expire, look people up in the company directory, hide new company rules, and block logins. Once we notice, chos cancels its handles and starts a clean VM. IT resets the file-sharing account. **If it is down**, offline login and local files still work. Shares stop.

## What is realistic

| Feature | Plan |
|---|---|
| Offline | Yes. A slow, salted hash ([Argon2id](https://www.rfc-editor.org/rfc/rfc9106)), with time and try limits. Windows remembers [10 people by default](https://learn.microsoft.com/troubleshoot/windows-server/user-profiles-and-logon/cached-domain-logon-information). Never for the high-risk accounts in [Protected Users](https://learn.microsoft.com/windows-server/security/credentials-protection-and-management/protected-users-security-group) |
| Clock | Within [5 minutes](https://learn.microsoft.com/troubleshoot/windows-server/windows-security/kerberos-protocol-registry-kdc-configuration-keys) of the domain. chos refuses big jumps, because network time can be faked |
| DNS | Company DNS [lists the domain controllers](https://learn.microsoft.com/windows-server/identity/ad-ds/manage/dc-locator) |
| Groups | Yes, from the ticket |
| Profile | The home folder becomes a network drive. No roaming profile: it holds [Windows registry data](https://learn.microsoft.com/windows/win32/shell/about-user-profiles) |
| Policy | A few Group Policy rules: who may log in, screen lock time, perhaps drive letters. They may only tighten chos, and old ones stay if updates stop. Settings lists every rule not applied |

## Shared folders

**Opening `\\server\share`:** Linux's SMB client in the Samba VM, shown in Files. The server decides what you may do, and chos never adds rights. **NFS:** version 4.1 with [Kerberos privacy](https://www.rfc-editor.org/rfc/rfc8881). The old method, where the PC just states who you are, is [known to be insecure](https://www.rfc-editor.org/rfc/rfc5531), so we refuse it.

**Sharing from chos:** Samba, off until you share a folder. The VM gets a handle to that folder only, read-only if the share is. NFS sharing comes later, if at all: [Windows PCs open only NFS 2 and 3](https://learn.microsoft.com/windows-server/storage/nfs/nfs-overview).

**Safety:** prefer SMB 3.1.1. Signing always on, as [Windows 11 Pro now expects](https://learn.microsoft.com/windows-server/storage/file-server/smb-signing). Encryption required on our shares. No guests. SMB1 is left out, with no switch. Home sharing, without a domain, needs NTLMv2, which Microsoft plans to [remove](https://learn.microsoft.com/windows-server/get-started/removed-deprecated-features-windows-server) from Windows Server. Its [Kerberos replacement](https://techcommunity.microsoft.com/blog/windows-itpro-blog/advancing-windows-security-disabling-ntlm-by-default/4489526) is still arriving, and is untested here.

**Permissions:** we offer "can open" (READ), "can change" (READ and WRITE) and "owner". Windows lists also have deny entries, and [their order matters](https://learn.microsoft.com/windows/win32/secauthz/how-dacls-control-access-to-an-object). Samba can [store them whole](https://www.samba.org/samba/docs/current/man-html/vfs_acl_xattr.8.html). If chos cannot express one, it refuses access.

**Finding PCs:** without SMB1, the Windows "Network" view uses [WS-Discovery](https://learn.microsoft.com/windows-server/storage/file-server/troubleshoot/smbv1-not-installed-by-default-in-windows), which [wsdd](https://github.com/christgau/wsdd) provides for Linux. Macs and Linux use [mDNS](https://www.rfc-editor.org/rfc/rfc6762). Names there can be faked, so they grant no trust.

## Firewall openings

Closed until the feature is turned on. Incoming: only from the local network, and only if it is marked Private.

| Feature | Out | In |
|---|---|---|
| [Log in](https://learn.microsoft.com/troubleshoot/windows-server/active-directory/config-firewall-for-ad-domains-and-trusts), join | Domain controllers only. TCP and UDP: 53, 88, 389, 464. UDP: 123. TCP: 135, 445, 636, 3268, 3269, 49152-65535 | None |
| Opening | 445/TCP; NFS 2049/TCP | None |
| Sharing | None | 445/TCP |
| Finding | 3702/UDP, 5353/UDP, 5357/TCP | Same |

## When

| Phase | Piece | Waits for |
|---|---|---|
| 6 | Local login, clock, DNS, firewall on real traffic | Network card driver, drives |
| 8 | Samba VM, join, domain login, shares both ways | The runner, **virtual network cards** |
| 9 | "Network" in Files, sharing and join screens | Phase 8 |

These phases are our proposal. The roadmap lists no clock, DNS, firewall, shared folders, Samba VM, virtual network card or drive encryption yet. Do not use domain login for real work before they all exist.

## Testing without a real network

Everything runs in virtual machines on a network with [no way out](https://www.qemu.org/docs/master/system/invocation.html), with a made-up domain, `chos.test`. [Samba is the domain controller](https://wiki.samba.org/index.php/Setting_up_Samba_as_an_Active_Directory_Domain_Controller). Microsoft's [Windows Server](https://www.microsoft.com/en-us/evalcenter/evaluate-windows-server-2025) (180 days) and [Windows 11 Enterprise](https://www.microsoft.com/en-us/evalcenter/evaluate-windows-11-enterprise) (90 days) trials come second. Read their terms first. The server trial must go online once, so activate it before it enters the lab.

1. Record all traffic: nothing leaves the lab. Join, leave, and change both computer keys.
2. The right password gives exactly the group's rights. Wrong passwords and barred accounts fail.
3. A fake domain controller, changed ticket, replayed reply or clock 6 minutes wrong is refused.
4. A hostile Samba VM cannot log in, and never holds your password, an administrator's password or the login key. It cannot weaken the Kerberos key. We time how fast it guesses a weak password.
5. Kill the Samba VM during login and during a file copy: no hang, no damaged local file.
6. Offline login works, then stops at its limits. Protected Users are refused.
7. Shares: read, write, deny, signing, encryption. SMB1, guests and NFS without Kerberos are refused.
8. Windows 11 and chos find and open each other's shares. A port scan finds only the openings above.

## What will not work

- Windows Hello for Business, [LAPS](https://learn.microsoft.com/windows-server/identity/laps/laps-overview), Credential Guard, most Group Policy.
- Security agents, drivers and other programs that need real Windows. Use a licensed Windows VM.
- At first: smart cards, and domains that [require Kerberos armoring](https://learn.microsoft.com/windows/client-management/mdm/policy-csp-admx-kdc#cbacandarmor).

## Decisions for you

1. ~~Is your work on AD or Entra ID?~~ **Answered: neither.** chos should support both where possible, tested on ones we set up.
2. **Home sharing first, or the domain?** We suggest home sharing. It is simpler and tests many shared parts.
3. **Is the safer login worth our own login checker and two computer accounts?** We suggest yes.
4. **How long may offline login last?** We suggest 14 days. Former staff could log in offline until then.
5. **May we use Microsoft's trial copies in the lab?** Without them, we cannot claim it works with Windows.
