# VeyShellSync for Windows

This legacy utility connects only to veyshell.tech. For [self-hosted sync](../../selfhost/) use the Windows app from the preview branch. Keep setup codes and private recovery keys out of this utility.

Transfer the Windows 2.5.4 server book to and from VeyShell Portable. This
standalone CLI uses manual snapshots. It does not merge edits or run in the
background.

Open PowerShell in a private local folder. Turn off transcripts and screen
sharing. Choose a command below. Never supply a recovery code as an argument.

| Command | Action |
|---|---|
| `./VeyShellSync.exe create` | Read Windows profiles, generate a fresh recovery code, then create a vault after confirmation. Save the code in a password manager and enter it on your other devices. |
| `./VeyShellSync.exe pull` | Enter your code to retrieve and authenticate the current revision. Confirm to export a new `VeyShell-profiles-N.veyra` file in the current folder. |
| `./VeyShellSync.exe push` | Enter your code, check how many records would change and confirm the exact revision to **replace all cloud profiles**. If the cloud changes in the meantime, pull and review the new revision. |

Before importing, **back up the Windows book**. In Windows 2.5.4, Restore
Book replaces profiles and settings. The exported archive contains only
profiles. Keep it private because the Windows archive format is unencrypted.
The CLI never modifies the live Windows book. Verify the destination host and
its SSH key before connecting.

The bridge reads only `%LOCALAPPDATA%\Veyra\profiles.tsv`. Each profile
needs a username. Only name, group, host, port, username and a profile ID
enter the encrypted payload. Keys, passwords, SSH fingerprints, icons and
settings remain local. A changed endpoint gets a new profile ID.

The service at `https://veyshell.tech` receives an opaque vault ID,
a derived access token, a revision and XChaCha20-Poly1305 ciphertext. It
can observe request times, IP addresses and sizes. The recovery code is the
only secret needed to read or replace the vault. The CLI keeps no copy and
cannot detect a server replay of an older valid revision across invocations.

## Build

Use the Go toolchain specified in go.mod. In this directory on Windows run

```powershell
go mod verify
go test .
go build -trimpath -o VeyShellSync.exe .
```

Tests use a temporary profile, a mock HTTP transport and an independent
libsodium vector with a synthetic master key. They do not contact the vault
service.
