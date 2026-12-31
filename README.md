<p align="center">
  <picture>
    <source media="(max-width: 600px) and (prefers-reduced-motion: reduce)" srcset="assets/readme/compact.png">
    <source media="(max-width: 600px)" srcset="assets/readme/compact.gif">
    <source media="(prefers-reduced-motion: reduce)" srcset="assets/readme/workbench.png">
    <img src="assets/readme/workbench.gif" width="97.5%" alt="VeyShell — Remote access for Windows">
  </picture><br>
  <a href="https://github.com/1atex/VeyShell/releases/latest"><picture><source media="(max-width: 600px)" srcset="assets/readme/download-sm.png"><img src="assets/readme/download.png" width="41.5%" alt="Download VeyShell for Windows x64"></picture></a>
  <a href="https://veyshell.tech/en/"><picture><source media="(max-width: 600px)" srcset="assets/readme/website-sm.png"><img src="assets/readme/website.png" width="24.7%" alt="VeyShell website"></picture></a>
  <a href="https://github.com/1atex/VeyShell/discussions"><picture><source media="(max-width: 600px)" srcset="assets/readme/discussions-sm.png"><img src="assets/readme/discussions.png" width="29.6%" alt="Discussions"></picture></a>
</p>

<p align="center">
  <strong>VeyShell</strong> puts SSH, SFTP, RDP, VNC and Telnet in tabs on Windows.<br>
  Dock SFTP beside a terminal, monitor servers and sync profiles on your own host.
</p>

<p align="center">
  <a href="#install-on-windows">Quick start</a> ·
  <a href="#server-monitoring">Monitoring</a> ·
  <a href="#sync-on-your-own-server">Self-hosted sync</a> ·
  <a href="#connect-codex-or-claude-code-over-mcp">MCP</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="ROADMAP.md">Roadmap</a>
</p>

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/terminal.png">
  <img src="assets/ssh-sftp.gif" width="100%" alt="Dock SFTP next to an SSH terminal, then select two files for a direct server-to-server copy">
</picture>

<sub>VeyShell 2.5.3 with simulated servers on localhost · [Still image](assets/terminal.png)</sub>

## Install on Windows

The Windows x64 client runs in English or Russian. [Get the latest release](https://github.com/1atex/VeyShell/releases/latest) and choose a package.

| Package | How to start |
| :--- | :--- |
| **Installer** | Run setup and launch the app from the final screen. The Start menu shortcut is named **Veyra**. |
| **Portable ZIP** | Extract the entire folder and run `Veyra.exe`. Veyra is the internal executable name. |

Already using [Scoop](https://github.com/1atex/scoop-bucket)? Run these commands in PowerShell.

```powershell
scoop bucket add veyshell https://github.com/1atex/scoop-bucket
scoop install veyshell/veyshell
```

Launch with `veyshell` and update this installation with `scoop update veyshell`.

The installer and executables in [GitHub Releases](https://github.com/1atex/VeyShell/releases/latest) use a self-signed certificate. Windows may show an untrusted publisher warning. See the release notes for checksums and update instructions.

**First launch.** Since 2.6.2, a new Windows profile shows a checked **Count this first launch anonymously** box. Uncheck it (or press Space) to opt out. Continuing with SSH, import, restore or sync sends one empty HTTPS request with the release version to veyshell.tech if checked. Dismissing the screen sends nothing. Existing profiles, upgrades and packaged Store builds do not send this event. No device ID, account, server address or session data is included. [Privacy details](https://veyshell.tech/en/privacy/#counts)

## First connection

1. Add a server or press <kbd>Ctrl</kbd> + <kbd>I</kbd> to [import SSH hosts from MobaXterm, Termius or OpenSSH](https://github.com/1atex/VeyShell/discussions/3). The guide includes an example you can preview offline and a Russian translation.
2. Compare the server’s SHA-256 host key fingerprint with a trusted copy before accepting it.

Open up to eight SSH tabs. These shortcuts work in the Windows client.

| Action | Shortcut |
| :--- | :--- |
| Split two sessions side by side | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>S</kbd> |
| Show or hide SFTP | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>F</kbd> |
| Open the full shortcut list | <kbd>F1</kbd> |

### SSH routes and terminal preferences in 2.6.3

Select a saved server and click **Proxy and SSH login** or press <kbd>F8</kbd>. Choose **SOCKS5** or **HTTP CONNECT**, enter a local or remote proxy such as `127.0.0.1:1080` or `[::1]:8080`, then save. The proxy resolves the target hostname. For an authenticated proxy, enter its own username and password or paste `host:port:username:password` into the address box. Windows Credential Manager stores proxy credentials locally. SOCKS5 username/password and HTTP Basic send credentials to the proxy without encryption. Use a trusted network. ProxyJump cannot be chained with these routes. A failed proxy connection stops the attempt. Route settings are local to this PC and take effect on the next login. Changing the route invalidates an existing MCP grant for that endpoint.

**Password / key** also works with standard single-password keyboard-interactive prompts such as FreeBSD OpenPAM. Additional challenges require a manual answer. SSH keepalives run after 30 seconds of inactivity. Reconnecting never replays input.

In **Terminal settings**, select **VGA** for a dark blue background in Midnight Commander. Click any of the 16 swatches to edit it. The **Custom** palette is saved separately. Choose **Classic** clipboard mode to copy on selection or Enter, paste on right-click and open command output with Ctrl + right-click. Ctrl + Shift + C/V use the physical key positions in both modes.

## Server monitoring

Open **Overview** in a Linux or FreeBSD SSH session. Check load, memory, swap, disk and network activity, then find the busiest processes. CPU utilization and transfer rates appear after the second sample.

On **FreeBSD**, search processes by owner, inspect running jails, manage enabled rc.d services and follow `/var/log/messages` or `/var/log/auth.log`. Service changes require confirmation and run with your SSH account's permissions. The interactive monitor needs no agent. The optional 24/7 collector and Telegram alerts require Linux with systemd.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/monitor.png">
  <img src="assets/monitoring.gif" width="100%" alt="Switch from live metrics to processes, containers, services and system logs">
</picture>

<details>
<summary>More screenshots · Transfers, Docker, Kubernetes and fleet monitoring</summary>

| Server-to-server transfers | Docker and Kubernetes |
| :--- | :--- |
| [![Two remote directories open side by side](assets/transfer.png)](assets/transfer.png) | [![Container and workload status](assets/containers.png)](assets/containers.png) |
| Copy files directly between Linux hosts when the source has SSH key access to the destination. | Inspect workloads alongside processes, services and logs. |

| Live monitoring | Fleet summary |
| :--- | :--- |
| [![CPU usage and host metrics](assets/monitor.png)](assets/monitor.png) | [![Health summary across seven hosts](assets/summary.png)](assets/summary.png) |
| Track CPU, memory, disk and network activity. Set up Telegram alerts for spikes. | Check selected hosts in parallel. VeyShell reuses open sessions and closes temporary connections after collecting metrics. |

</details>

## Other connections on Windows

Use the **+** menu, press <kbd>Ctrl</kbd> + <kbd>K</kbd> or right-click a saved server and choose **RDP · VNC · Telnet · Raw TCP**. Choose the protocol, check the address and port, then select **Open**. Each connection runs in its own VeyShell tab. Switching tabs keeps the connection open. Closing the tab disconnects immediately.

| Protocol | In the Windows client since 2.6.1 | Default port |
| --- | --- | ---: |
| RDP | Windows Remote Desktop control with Windows credential prompt and smart sizing | 3389 |
| VNC | RFB 3.3, 3.7 and 3.8 with Raw encoding, keyboard, mouse and desktop resizing | 5900 |
| Telnet | Terminal with echo negotiation, terminal type and window size updates | 23 |
| Raw TCP | Text terminal without Telnet negotiation | 80 |

No extra viewer or terminal installation is required on a standard Windows system. RDP needs the Windows Remote Desktop ActiveX component. Verify the server certificate before signing in. Redirection of the clipboard, drives, printers and local devices is disabled.

VNC accepts a classic VNC password of up to 8 UTF-8 bytes. Leave it empty only for a server configured without authentication. VNC has no TLS or clipboard sharing in this version.

> [!WARNING]
> **VNC, Telnet and Raw TCP traffic is unencrypted.** Use a trusted private network or a protected tunnel. These connections go directly to the address you enter and do not inherit SSH gateway settings, passwords or keys.

<details>
<summary>See a Telnet session in a VeyShell tab</summary>

![Open a Telnet connection in a VeyShell tab](assets/other-connections.png)

</details>

## X11 forwarding

**X11 forwarding** starts the bundled X server on demand. The remote host needs `xauth` and SSH forwarding enabled for X11. Enable it only for hosts you trust.

## Sync on your own server

Keep the server list on one device, use VeyShell sync, or run the [open-source vault](selfhost/) on your own Linux host. The Windows client and the Linux, Android and iOS preview clients encrypt profiles before upload. Saved passwords and exportable SSH keys require a separate opt-in. Self-hosted vaults work without Google or a VeyShell account. [Individual device access](selfhost/README.md#revoke-one-device) lets the owner revoke one pairing code and rotate the vault encryption key while keeping the other devices connected.

Start with the [English deployment guide](selfhost/README.md) or [инструкция на русском](selfhost/README.ru.md). Both cover the data visible to the operator, pairing, backups and recovery.

**Preview clients.** [Linux, Android and iOS 2.6.3 downloads](https://github.com/1atex/VeyShell/releases/tag/v2.6.3) · [Preview source](https://github.com/1atex/VeyShell/tree/45616f2fb40a2bf631172cc8480c28ab933d5a75/portable). The preview clients support SSH, SFTP and encrypted profile sync. Linux x64 users can choose a DEB or a tarball. The iOS IPA needs Apple signing. The Android test certificate changed. Back up profiles and check that you have your SSH credentials before removing preview 0.2.0. The new APK cannot install over it.

**Device access.** Every device code grants read and write access to the entire synced book. Revoking a code blocks future sync for all its copies. It cannot remove data already downloaded or disconnect existing SSH sessions. Keep the owner key offline and refresh any Google recovery backup after switching to device access.

## Connect Codex or Claude Code over MCP

The local MCP server runs over stdio on Windows. [Try the deployment demo](https://veyshell.tech/en/mcp/?utm_source=github) · [Browse agent tools on ToolIndex](https://toolindex.org/)

> [!IMPORTANT]
> A grant lets an agent run commands as your SSH user without asking each time, even while the app is closed.

1. Choose a low-privilege SSH profile. Right-click it, copy the MCP setup instructions and review the grant. Keep the command private and out of version control.
2. In PowerShell, run the line for your client. Codex stores the binding in your personal configuration. Claude Code uses the current project.
3. Ask the agent to call `server_info` and verify the host. On a Unix host, use `ssh_exec` with `id -un` to check the remote account.
4. For a group, start with `group_info` and specify the target IDs for each command or SFTP upload. Check each result separately.

### Upload permissions

Right-click a bound host or group and open **MCP upload access**. The default asks before each transfer. Block uploads entirely, or select a local build folder to allow unattended uploads from that folder and its subfolders only. Use a dedicated output folder without credentials. Other local paths and links are blocked in folder mode. Each host and group binding has its own setting. This controls only `sftp_upload`. It does not restrict remote shell commands.

Check `sftp_upload.mode` in `server_info` or `group_info`.

### When a connection drops

For `ssh_exec`, a lost connection or timeout after dispatch can yield `status: "unknown"`. Check the remote state before retrying. Group results count `succeeded`, `failed` and `unknown` separately. An unknown result sets `isError`.

Choose **Revoke MCP access** when finished.

## Benchmarks

### One SSH session in the background

Each client received the same stream of 1,000 lines per second from a local SSH server. Memory is in MiB. CPU is the percentage of the whole machine used by the client and its helpers. Values are medians of three launches. The full results include the CPU range for streaming.

![Private memory for one background SSH stream in MiB. PuTTY 0.83 used 4.9, VeyShell 2.5.3 used 33.4, MobaXterm Home 26.7 used 79.6 and Tabby 1.0.238 used 329.2.](assets/readme/memory.png)

<details>
<summary>Full results · Private memory, total memory and CPU range</summary>

| Windows client | Private idle | Private stream | Total idle | Total stream | CPU idle | CPU stream |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| PuTTY 0.83 | 3.7 | 4.9 | 18.4 | 19.7 | <0.01% | 0.13% (0.01–0.21%) |
| VeyShell 2.5.3 | 29.4 | 33.4 | 57.3 | 61.3 | <0.01% | 0.69% (0.42–2.26%) |
| MobaXterm Home 26.7 | 74.7 | 79.6 | 187.7 | 193.9 | 0.34% | 1.45% (1.38–1.52%) |
| Tabby 1.0.238 | 309.0 | 329.2 | 623.4 | 644.8 | 0.11% | 1.70% (1.60–2.60%) |

</details>

PuTTY used the least memory. VeyShell used 33.4 MiB of private memory while streaming, compared with 79.6 MiB for MobaXterm Home and 329.2 MiB for Tabby. VeyShell’s CPU use varied considerably across launches.

<details>
<summary>How to read the comparison</summary>

- Windows 11 Pro, Ryzen 5 5600X, 12 logical processors. Each client ran in the background with a 1440 × 900 client area. The windows stayed open without being minimized. A point near the center was covered at every sample. This measures background resource use. It does not measure frame rate, input latency or file transfer speed.
- Each launch used a new SSH session against Paramiko on loopback. The server sent 96 initial lines, then 15 seconds of idle time and 15 seconds of streaming in batches of 50 lines every 50 ms. The terminal had to answer a cursor position query after the stream.
- Each phase included 3 seconds of warm-up and 12 seconds of measurement. Four of 16 attempts were repeated in full after window state or focus changes. Memory uses the median of 12 samples per launch. CPU uses the change in process time over the full measurement interval.
- Private and total working sets are summed across the client process tree. Total working sets may count shared pages more than once. Values below 0.01% include readings below the timer resolution.
- The terminal grids, negotiated ciphers and background services varied. VeyShell had polling off. MobaXterm Home used its bundled SSH client without the SFTP browser and included the X server. The raw data records settings and process names for each client.

</details>

[Raw samples, executable hashes and methodology](assets/comparison-2.5.3.json)

### Eight SSH tabs

| Version | Workload | Private working set | Total working set | CPU |
| :--- | :--- | ---: | ---: | ---: |
| 2.5.0 | Idle | 36.1 MiB | 61.6 MiB | <0.01% |
| 2.5.1 | Idle | 37.2 MiB | 66.4 MiB | <0.01% |
| 2.5.0 | 1,000 lines/s in one tab | 39.0 MiB | 64.6 MiB | 3.49% |
| 2.5.1 | 1,000 lines/s in one tab | 39.8 MiB | 69.1 MiB | 1.77% |

With one tab streaming output, median CPU use fell from 3.49% to 1.77% while the total working set grew by 4.5 MiB. These measurements apply to the two builds listed above.

<details>
<summary>Test setup and timing</summary>

- Windows 11 Pro build 26300, Ryzen 5 5600X, 12 logical processors. CPU is expressed as a share of the whole machine.
- Eight local SSH sessions against Paramiko, 1440 × 900 window, inspector open, automatic polling off.
- Each tab received 96 initial lines. During the streaming stage, the foreground tab received 50 ASCII lines every 50 ms while the other seven stayed connected.
- Three launches per version. Each stage used a 3-second warm-up and a 12-second measurement window. The table shows medians across launches.

</details>

[Raw samples and executable hashes](assets/benchmark-2.5.1.json) · [Interactive comparison](https://veyshell.tech/en/#benchmarks)

## Build from source

VeyShell uses Rust, Win32, Direct2D and DirectWrite. On Windows x64, install Rust 1.94 or later with the `x86_64-pc-windows-msvc` toolchain, Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK, and Python 3. Make sure `curl.exe` and `tar.exe` are on your PATH.

Run these commands in PowerShell from the repository root.

```powershell
cargo build --workspace --release --locked
python tools/prepare_x11.py
.\target\release\Veyra.exe
```

The Python script downloads pinned Cygwin/X packages, verifies their SHA-512 hashes and places `X11.tar` beside the executable. To prepare corresponding source archives for redistribution, use `python tools/prepare_x11.py --sources`.

Run tests with `cargo test --workspace --release --locked` or inspect the [Windows build workflow](.github/workflows/build.yml).

### GitHub Actions

[![Windows build](https://github.com/1atex/VeyShell/actions/workflows/build.yml/badge.svg)](https://github.com/1atex/VeyShell/actions/workflows/build.yml)

Every push and pull request runs formatting checks, Clippy, tests and a Windows x64 release build. To download a build, open a successful [workflow run](https://github.com/1atex/VeyShell/actions/workflows/build.yml) and look under **Artifacts**.

- **VeyShell-Windows-x64-unsigned** includes a portable ZIP, an NSIS installer and SHA-256 checksums.
- **X11-sources** contains the matching Cygwin/X source packages.

CI builds are unsigned.

## Questions and feedback

[Changelog](https://veyshell.tech/en/changelog/) · [Import sessions](https://veyshell.tech/en/guides/import-sessions/) · [SSH proxies and jump hosts](https://veyshell.tech/en/guides/ssh-proxy/)

- [Ask a question](https://github.com/1atex/VeyShell/discussions/categories/q-a) or [discuss an idea](https://github.com/1atex/VeyShell/discussions/categories/ideas). English and Russian are both welcome.
- [Report a bug or request a feature](https://github.com/1atex/VeyShell/issues/new/choose). Keep credentials, MCP setup commands, real addresses and usernames out of public reports.
- For sensitive issues, [contact the developer privately](https://veyshell.tech/en/support/).

## License

VeyShell source code is licensed under the [GNU General Public License v3.0 only](LICENSE). UI assets and third-party components retain their respective licenses.
