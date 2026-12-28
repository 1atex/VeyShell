# Run your own VeyShell sync server

[Русская версия](README.ru.md) · [Client source](../) · [Vault code](main.go) · [Storage](store.go)

Sync a list of SSH servers between devices using a Linux host you control. The server stores one encrypted snapshot per vault. It does not open SSH connections, run commands, or need a Google account. If you only use one device, you can leave sync off.

**Use preview clients from `preview/portable` on all devices.** [Windows builds](https://github.com/1atex/VeyShell/actions/workflows/build.yml?query=branch%3Apreview%2Fportable) · [iOS, Android and Linux builds](https://github.com/1atex/VeyShell/actions/workflows/portable.yml?query=branch%3Apreview%2Fportable). CI artifacts require a GitHub login. The Windows preview and iPhone IPA are unsigned. The IPA requires signing before installation. Windows 2.5.4 and the legacy standalone bridge cannot use this server.

## Set up the first device

Use a dedicated DNS name pointing to a Linux host with Git, Docker Engine and Compose v2. Make sure both A and any AAAA records reach the server. The included [Caddy configuration](Caddyfile) needs ports 80 and 443 free and reachable for [automatic HTTPS](https://caddyserver.com/docs/automatic-https). If you already run a reverse proxy, see below. Replace `sync.example.org` in the commands.

```sh
git clone --branch preview/portable --single-branch https://github.com/1atex/VeyShell.git
cd VeyShell/selfhost
sh setup.sh sync.example.org
curl -fsS -o /dev/null -w '%{http_code}\n' https://sync.example.org/healthz
```

Wait for **204**. Certificate issuance can take a moment. Run `docker compose ps` if it fails. Check DNS and firewall rules before retrying. Never disable certificate validation.

1. In a private terminal run `sh setup.sh show`. Copy the whole line in the form `sync.example.org#…`. This **setup code** authorizes new vaults. Keep it out of tickets, shell history, screenshots and browser address bars.
2. On the device with the current server list open **Sync → Create on my server**. Paste the setup code into the masked field. Verify the exact HTTPS destination before approving. To include saved SSH credentials, enable that option explicitly and confirm the upload. Check that the first revision has arrived.
3. Save the **recovery key** beginning with `vsh1.` in a password manager. On Windows use **Manage vault and sync manually → Copy recovery key**. A backup of the server alone cannot recover this key.
4. On an empty second device, open Sync. Scan the pairing QR on iPhone or enter the recovery key. Confirm the hostname and choose whether to receive secrets. Verify each SSH host fingerprint separately against a trusted source.

The setup code does not unlock existing vaults. Each vault has a different recovery key. **The QR contains the entire recovery key.** Hiding it after 60 seconds does not invalidate saved copies. Only pair your own trusted devices. Any holder can download, change and delete the vault, including future uploads.

## What is protected

| Data | Visibility |
|---|---|
| Names, groups, addresses, ports, usernames and profile IDs | Encrypted on the client before upload. |
| Saved passwords, exportable OpenSSH keys and saved passphrases | Included only with explicit credential sync. Hardware-backed keys and SSH agent keys cannot be copied this way. |
| Terminal history, trusted host fingerprints and appearance preferences | Excluded from the sync snapshot. Local files and device backups have their own protection requirements. |
| Server and reverse proxy | Can observe source IP, timing, vault ID, revision and payload size. TLS termination exposes the request credentials to the operator. The vault service stores a token hash, revision, size and ciphertext. The private server also stores the setup token. |

The client generates a random 32-byte recovery secret. [HKDF-SHA-256](https://www.rfc-editor.org/rfc/rfc5869) derives separate values for the vault ID, access token and content key, bound to the canonical HTTPS authority. [XChaCha20-Poly1305](https://doc.libsodium.org/secret-key_cryptography/aead/chacha20-poly1305/xchacha20-poly1305_construction) authenticates each snapshot with a fresh 24-byte nonce and associated data containing the protocol version, ID and revision. See the [Rust](../app/src/sync_api.rs) and [Dart](../portable/lib/vault.dart) implementations. The server receives a bearer token, never the recovery secret or the content key.

The server can deny service, erase data or replay an older valid snapshot. A returning device can detect a revision below its saved one. A new device cannot independently prove freshness. A compromised device or a leaked pairing code defeats this protection. This preview has no independent security audit or individual device revocation.

Private vaults have **no fallback to veyshell.tech and no Google recovery**. Other features, such as update checks or opt-in usage counts, have separate network settings. See [privacy details](https://veyshell.tech/en/privacy/#sync).

## Backups, changes and recovery

Run commands in `selfhost/` on the Docker host. Back up into an existing private directory, outside the checkout. Use a new absolute filename each time.

```sh
sh setup.sh backup /private/veyshell-01.tar
```

The service pauses briefly. The archive includes encrypted vault records and metadata. It excludes the setup token, TLS keys and recovery secrets. Store the archive separately from recovery keys and protect it from tampering. Its checksum detects accidental damage only.

To restore, prepare a **fresh, empty** installation with the same hostname and port. Keep devices offline during the change. Run `sh setup.sh restore /private/veyshell-01.tar`, then check health and compare revisions before syncing. If the restored copy is older, keep the newest local list and create a fresh vault. Do not start the old and new instance simultaneously for the same DNS name.

- **Change the setup code** with `sh setup.sh rotate`, then `sh setup.sh show`. Existing devices and recovery keys continue to work.
- **Lost phone or exposed QR** — disconnect other devices, rotate exposed SSH credentials, create a new vault from a trusted list, re-pair trusted devices and retire the old vault. Unlinking one device only removes its local binding.
- **Move from the hosted service** — save the old key and local data, pause sync on all devices, unlink the source device and create a private vault from its local list. Verify on an empty second device before deleting any old data. Lists do not merge. Changing the domain also needs a fresh vault. An old hosted vault and Google key backup remain until separately removed.
- **Update** — back up first, review the new revision, run `git pull --ff-only` and rerun `sh setup.sh sync.example.org`. Keep the Compose project name and named volumes. Removing volumes destroys server data. Deleting a vault does not erase backups or downloaded copies.

## Operator notes

The included Compose stack uses one unprivileged Go process and a private volume. Only Caddy publishes ports. The service accepts up to 1,024 vaults of 1 MiB each, 8 simultaneous operations, 4 creations per client IP per hour and 64 creations per hour overall. Rate counters live in memory. Keep enough disk space for temporary writes and backups.

With a custom proxy, keep the backend private, use a trusted HTTPS certificate, preserve `Authorization`, `X-VeyShell-Create`, `If-Match`, `If-None-Match` and response `ETag`. Replace incoming `X-Real-IP` at the trusted edge. Disable request logging, caching and redirects on the API. Forward `/sync/v1/vault/*` and `/healthz` unchanged. The setup script uses the default HTTPS port. A manually configured alternate port must be included in the setup string, e.g. `sync.example.org:8443#…`. Raw IPs, URL paths and insecure HTTP are rejected.

If creation fails after sending a request, first check whether the vault exists by downloading it. If no vault was created, keep the local data, unlink and create again with the current setup code. If two devices edit the list, compare copies before replacing either. Revision conflicts prevent silent overwrites.

[Automated checks](../.github/workflows/selfhost.yml) exercise Go storage, TLS, pairing credentials, two-client updates, conflicts and deletion against a disposable server. On Linux, run `go test -race ./...` in this directory.
