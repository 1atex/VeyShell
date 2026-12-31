# VeyShell roadmap

[Download for Windows](https://github.com/1atex/VeyShell/releases/latest) · [Report a bug](https://github.com/1atex/VeyShell/issues/new/choose) · [Suggest an idea](https://github.com/1atex/VeyShell/discussions/categories/ideas)

I started VeyShell because I kept the same servers in several tools. My priority is to use one address book from my desk and my phone, and to know exactly which machines an agent can reach.

## What you can try today

| Platform | Status | What to try |
| --- | --- | --- |
| Windows x64 | [Stable 2.6.3](https://github.com/1atex/VeyShell/releases/tag/v2.6.3) | SSH, SFTP, RDP, VNC, Telnet, monitoring and local MCP access |
| Linux x64, Android and iOS | [Preview builds](https://github.com/1atex/VeyShell/releases/tag/v2.6.0) | Connect over SSH, transfer a file and sync a test profile. The iOS app needs signing. |
| Sync server | [Self-hosting guide](selfhost/README.md) | Pair two devices, revoke one and check that the other still syncs |

## Testing now

- **SSH after a network change.** Leave a session idle for 30 minutes, change networks and try reconnecting. The window should stay responsive and the client should never replay a command. [Follow issue #8](https://github.com/1atex/VeyShell/issues/8).
- **FreeBSD sign-in.** Check password prompts against real OpenPAM configurations, including a second authentication step. A stored password should never be sent as a one-time code.
- **Portable clients.** Check a new install and an upgrade separately. Keep the release notes explicit about signing, backups and any platform that needs a fresh install.

## Next priorities

| Work | What I want to be able to do |
| --- | --- |
| Android updates | Install a new preview over the previous one without losing local profiles. This needs a consistent release signing identity. |
| iOS distribution | Install a signed build on a physical iPhone and test QR pairing, SSH reconnect and revocation. No App Store or TestFlight date yet. |
| SSH routes | See the path to a host before connecting and tell which hop failed without exposing a proxy password in a report. |
| Group operations | Find the hosts where a command finished, failed or lost its connection, and review those with an unknown outcome before deciding whether to retry. |

## Ideas under discussion

- Copy a large file through an authorized jump host without storing a temporary copy on its disk. The first test is a file larger than the free space on the jump host.
- Review a desktop agent's proposed action from a phone. Pairing for profile sync alone should never grant permission to execute commands.

These priorities can change with testing. If you hit a problem, include your OS, VeyShell version, what you tried and the result you expected. English and Russian are both welcome. Please remove server addresses, access codes and credentials. Send sensitive reports [privately](https://veyshell.tech/en/support/).
