# cfbartifacts guide

## Run a server

Download `cfbartifacts-server-<platform>` from [GitHub Releases](https://github.com/cofob/cfbartifacts/releases/latest). Verify it against `SHA256SUMS` and install as `cfbartifacts-server`. Since v0.2.0 the `cfbartifacts-<platform>` download is the CLI. Update server service units and install scripts when upgrading from v0.1.0. The archive format and configuration are unchanged.

1. Create a private bucket or reserve a prefix for one instance. Use an account with ListBucket, GetObject, PutObject, ListMultipartUploadParts and AbortMultipartUpload for this prefix. Allow multipart operations. Disable object expiration on completed data. Configure a lifecycle rule for incomplete multipart uploads. Keep the bucket private even when you publish a link.
2. Create an OIDC client, for example in Keycloak. Use client authentication, standard flow, PKCE S256 and the exact callback `https://artifacts.example.com/auth/callback`. The app handles device codes itself.
3. Put the server behind an HTTPS proxy. Pass the original Host, allow request bodies up to 600 MiB, turn off request buffering and allow time for S3 verification. Keep access logs free of credentials, public link tokens, authorization codes and presigned URLs.
4. Configure the service.

```sh
cfbartifacts-server setup
# Edit config.toml. See config.example.toml for the keys.
cfbartifacts-server check
cfbartifacts-server serve
```

With a blank `owner_sub`, a successful sign-in displays the subject ID without granting access. Set that ID and restart. Use the same OIDC issuer and subject after moving to another machine.

`CFBARTIFACTS_CONFIG` selects the TOML file. Environment variables override the file, e.g. `CFBARTIFACTS_S3_BUCKET`. Use `CFBARTIFACTS_OIDC_CLIENT_SECRET_FILE` and `CFBARTIFACTS_S3_SECRET_ACCESS_KEY_FILE` for mounted secrets. Environment-only configuration works without a TOML file. The default listener is `127.0.0.1:8080`.

| Provider | Endpoint | Region |
| --- | --- | --- |
| Amazon S3 | Leave empty | Bucket region |
| Cloudflare R2 | `https://<account>.r2.cloudflarestorage.com` | `auto` |
| Backblaze B2 | `https://s3.<region>.backblazeb2.com` | Bucket region |
| Local VersityGW | `http://127.0.0.1:18084` | `us-east-1` |

Set `s3_path_style = true` for local endpoints and providers that require it. The CLI must reach the configured endpoint for direct transfers. The web app streams via the service and needs no bucket CORS. For a separate browser client using direct URLs, allow its exact origin, GET, PUT, HEAD, Range and signed request headers, and expose ETag, Content-Length and Content-Range.

### Container

To install without a registry account, download `cfbartifacts-docker-amd64.tar.gz` or `cfbartifacts-docker-arm64.tar.gz` from [GitHub Releases](https://github.com/cofob/cfbartifacts/releases/latest). Verify the file against `SHA256SUMS`, then run `docker load -i cfbartifacts-docker-amd64.tar.gz` with the selected filename. Use the versioned image name printed by Docker in the command below.

```sh
docker run --rm -p 127.0.0.1:8080:8080 \
  -v cfbartifacts:/data -v "$PWD/config.toml:/run/config.toml:ro" \
  -e CFBARTIFACTS_CONFIG=/run/config.toml ghcr.io/cofob/cfbartifacts
```

Make the configuration readable by UID 10001. The image includes CA certificates and web assets. The server requires no tar executable. For local builds run `scripts/build.sh`, then `scripts/image.sh --load -t cfbartifacts:local`. With a multi-platform builder use `--platform linux/amd64,linux/arm64`.

### NixOS

```nix
{
  imports = [ inputs.cfbartifacts.nixosModules.default ];
  services.cfbartifacts = {
    enable = true;
    domain = "artifacts.example.com";
    configFile = "/run/secrets/cfbartifacts.toml";
    nginx = true;
  };
}
```

## CLI

Download the binary for your OS and CPU from [GitHub Releases](https://github.com/cofob/cfbartifacts/releases/latest) and check it against SHA256SUMS. For local development use the binary under target/debug. Type `cfbartifacts help` or append `--help` to a command.

```sh
cfbartifacts login https://artifacts.example.com
cfbartifacts project create music --title MusicSync
cfbartifacts use music
cfbartifacts upload ./build --to android-release --tag release
cfbartifacts upload ./build --to android-release --storage files-dedup
cfbartifacts search "android" --project music
cfbartifacts versions android-release
cfbartifacts files android-release@v1
cfbartifacts download android-release@v1 --file app.apk -o output
cfbartifacts edit android-release --editor
cfbartifacts verify android-release
```

Use `project/name@v2`, a unique version ID prefix or `@latest`. A project and artifact have stable slugs. Reusing an artifact name adds a version. The original artifact description stays editable separately from each version. Use `--metadata path.json` for structured metadata, `--dry-run` to inspect input files offline and repeated `--exclude name` to skip directory or file names. Inputs must be regular files and directories with UTF-8 paths. Hidden files are included. Check the selection for secrets before uploading.

The CLI prompts in a terminal. For scripts use `--non-interactive`, `--json` and explicit options. Use `--yes` for deliberate confirmations. Progress goes to stderr. Exit codes are 0 for success, 1 for an operation error and 2 for invalid command syntax. Generate shell completions with `cfbartifacts completions bash`, `zsh`, `fish` or `powershell`.

### Sign-in and profiles

- Local sign-in opens the browser and receives a PKCE callback on a temporary loopback port. SSH and headless Linux use device codes. Force this with `login <url> --device`. Check the code on both devices.
- The system keyring stores credentials by default. On a headless system explicitly use `--file` for local credentials in a private file. Protect the profile directory with OS permissions. `--session` prints a short-lived access token instead. Pass it as `CFBARTIFACTS_TOKEN` with `--server <url>`. Keep token output out of logs.
- Use `--profile work`, `auth list`, `auth switch work`, `auth status` and `logout`. Set `CFBARTIFACTS_HOME` to override the local profile and transfer directory. Each connection is independently revocable in the web app.
- A CLI login has owner access to all files, sharing and approval decisions. Only the web session can administer MCP grants and storage. Use a separate OS user or container for untrusted agents that can run shell commands. A ticket command ignores human credentials, but a process that can read the owner's credentials could use them separately.

### OpenPGP

Install GnuPG 2 (`gpg`) on the client. Set the key file or public HTTPS URL and verify the full primary fingerprint with the recipient independently. Each encryption uses a temporary keyring. Short IDs, subkey fingerprints, mismatches and failed encryption stop the upload.

```sh
export CFBARTIFACTS_PGP_KEY=recipient.asc
export CFBARTIFACTS_PGP_RECIPIENT="$FINGERPRINT"
cfbartifacts encrypt ./report.pdf --to music/report
cfbartifacts encrypt ./build --exclude .git --to music/build --direct
cfbartifacts encrypt - -o backup.gpg < report.pdf
```

A single file or stdin becomes `data.gpg`. A directory or multiple paths become one `archive.tar.gpg` with the original filenames inside the encrypted tar stream. Only ciphertext is staged on disk. Allow enough space for it under `CFBARTIFACTS_HOME`. Use `resume <transfer-id>` after a network interruption. Keep artifact names, descriptions and public key URLs free of sensitive data. The server sees those fields, ciphertext size and digest, timestamps and the recipient fingerprint. A local key file path stays on the client.

```sh
cfbartifacts download music/report -o out
gpg --output report.pdf --decrypt out/data.gpg
cfbartifacts download music/build -o out
gpg --output build.tar --decrypt out/archive.tar.gpg
tar -tf build.tar
```

Check the decryption result before opening or extracting the output. For MCP, request a `files` upload ticket with a neutral title and description. Use the same key settings and pass only the ticket on stdin.

```sh
printf '%s\n' "$TICKET" | cfbartifacts encrypt ./private --server "$SERVER" --ticket-stdin
```

Repeat the command to resume a ticket upload. The CLI reuses the saved ciphertext. On servers older than v0.2.0, include public `encryption` metadata in `prepare_upload` for ticket uploads. Never send the plaintext to `save_text`.

### Transfers and backups

Choose storage before calling `prepare_upload`. Keep `files` for frequent individual downloads, per-file approvals or `cfbartifacts encrypt`. Choose `files-dedup` to reuse unchanged files from previous versions. For a directory with many small files that you restore together, prefer `tar-zst`. Packing saves S3 requests even when compression saves few bytes. Start with a full snapshot before using `tar-zst-incremental`.

```sh
cfbartifacts upload ./tree --to music/source --storage tar-zst
cfbartifacts upload ./tree --to music/source --storage tar-zst-incremental
cfbartifacts restore music/source@latest -o restored
cfbartifacts transfers
cfbartifacts resume <transfer-id>
cfbartifacts cancel <upload-id>
```

GNU tar is required on the CLI machine for full and incremental tar snapshots. Install GNU tar on Linux, `brew install gnu-tar` on macOS, or use MSYS2 tar or WSL on Windows. Zstandard is built in. Keep the local work directory outside the source. It needs space for the compressed archive until completion. Use a stable source filesystem and quiesce writes before taking snapshots.

### Record an artifact stored elsewhere

Select **Record external** or call the MCP tool `save_fileless` with `project`, `name`, `title` and `storage`. Describe where the export lives and how to retrieve it. Reuse its name to record a new location.

```sh
cfbartifacts fileless --to music/export --title "Studio masters" --storage "Offsite disk 3, folder Masters/2027"
cfbartifacts show music/export@v1
```

Only metadata goes to S3. The location is searchable and visible to anyone with catalog access. Keep secrets and signed links out of it. The service never fetches the external data, issues a transfer ticket for it or publishes it. A version stores the mode in `storage` (`fileless`) and the location in `meta.storage`.

### Browse an archive

Open an artifact and choose a version. Browse a snapshot directly, or click a `.tar.zst` or `.tzst` file. Filter by path, click a file to preview it, or select files and folders across directories. **Download selected** returns one file as-is or a ZIP with relative paths. The original archive remains available.

```sh
cfbartifacts unpack music/source@v2
cfbartifacts unpack music/source@v2 --path README.md --preview
cfbartifacts unpack music/source@v2 --path docs/setup.md -o setup.md
cfbartifacts unpack music/source@v2 --path README.md --path docs/setup.md -o docs.zip
cfbartifacts unpack music/build --archive dist/bundle.tar.zst
```

For MCP, call `prepare_download` for the whole snapshot chain or the exact standalone archive. Pass its ticket on stdin with `unpack --server "$SERVER" --ticket-stdin` and omit the artifact argument. **Approval covers the archive**, including older layers. Selective extraction limits the bytes sent to the client. Use `files` to restrict access to individual files.

The server scans compressed layers and checks their SHA-256 before sending selected bytes. Text previews stop at 1 MiB. A request can select up to 1,000 regular files totaling 2 GiB and scan up to 32 GiB of decompressed tar data. Two requests can run at once. Allow temporary space in the server data directory for the selections. For larger transfers or unsupported entries such as links and sparse files, download the original archive. Use the normal download or restore commands for resumable transfers.

A transfer uses equal-sized parts starting at 32 MiB. Keep the source files and local state until the transfer finishes. After interruption the client reconciles parts with S3 and continues downloads from a local partial file. Expired multipart uploads restart for the affected file. Ordinary uploads are checked by reading the object back. Add `--direct` to use five-minute S3 URLs for the payload. Direct uploads record the client's SHA-256 and server-checked size. Download and `verify` perform a full hash check. One transfer ticket can be reused for retries within its scope and lifetime.

## MCP

Add `https://artifacts.example.com/mcp` as a Streamable HTTP server. The owner chooses projects and a policy in the browser. OAuth uses dynamic registration and PKCE. The default preset for a selected project is Contributor. A project rule replaces the wildcard rule. Wildcard access includes future projects.

| Preset | Catalog | Upload | Download | Other |
| --- | --- | --- | --- | --- |
| Inbox | No | New artifacts only | Deny | Generated names |
| Catalog | Yes | No | Deny | |
| Contributor | Yes | Yes | Ask | |
| Reader | Yes | No | Allow | |
| Maintainer | Yes | Yes | Allow | Edit and archive |

Custom policies also control project management, direct transfer and key locations. Downloads include text, previews and byte ranges. Catalog access exposes descriptions, origins, paths, sizes and checksums. Avoid putting private content in descriptions. Store encryption references under `encryption`, never actual key material.

1. Call `get_permissions`, then `list_projects`, `search` or `list_artifacts` where allowed.
2. Use `save_text` for a small note or `prepare_upload` with project, name, description, storage and provenance. The result includes installation instructions and a command. Configure `releases_url` if you host binaries yourself.
3. Supply the returned ticket on stdin to the CLI. Keep the ticket out of the command line and logs. A completed CLI upload finalizes the version. An HTTP client can use the [transfer API](ARCHIVE.md#http-tickets).
4. Call `prepare_download` with the exact path and reason. If approval is pending, show the owner the request URL. Use `approval_status` after approval. To make an incremental upload under Ask, request only `snapshot.snar` on the latest version and pass its approved request ID as `snapshot_approval` to `prepare_upload` before redeeming it for a download.

```sh
printf '%s\n' "$TICKET" | cfbartifacts upload --server "$SERVER" --ticket-stdin ./build
printf '%s\n' "$TICKET" | cfbartifacts download --server "$SERVER" --ticket-stdin -o restored
```

An approval pins the requesting connection, immutable version and file set. Pending requests expire after 30 minutes. Approval permits one resumable operation for up to 24 hours. Inspect all layers of incremental archives before approving. Revocation blocks new requests. Already signed URLs may work until they expire.

```sh
cfbartifacts approvals
cfbartifacts approval show <id>
cfbartifacts approve <id>
cfbartifacts deny <id>
```

### Publishing

Only an owner can publish. Save the link when it is created. S3 retains its hash. A public page shows the chosen title, public description and files. Fixed links pin one version. A live link follows complete owner uploads. A new MCP upload pauses the link until the owner approves that exact version. Incremental archives cannot be shared. Revocation disables the page and subsequent downloads through it.

```sh
cfbartifacts share create music/android-release@v1 --expires 7d
cfbartifacts share create music/android-release --latest --file app.apk
cfbartifacts share list
cfbartifacts share publish music/android-release <share-id>
cfbartifacts share revoke <share-id>
```

## Development

For the CLI alone, run `cargo build --locked -p cfbartifacts --profile compact`. The output is `target/compact/cfbartifacts`. The CLI build needs no web assets or S3 SDK.

Build both packages and run the test suite with GnuPG 2 available.

```sh
nix develop
(cd web && npm ci && npm run check && npm run build)
cargo build --locked --workspace --examples --bins
cargo test --locked --workspace
scripts/test-local.sh
```

The test script runs VersityGW on 18084, the example OIDC issuer on 9000 and the service on 18083, all on localhost. The example uses OpenSSL 3 to generate a temporary key and signs everyone in. Never deploy it. For Chromium tests set `WEB_TEST=1` with Playwright available to Node and optionally set `CHROMIUM` to the browser executable. Use `CFBARTIFACTS_TEST_EXTERNAL=1` only with a disposable bucket and test credentials. That mode writes to a new prefix and leaves the objects for inspection.

Release automation builds Linux musl and macOS for x64 and arm64 plus Windows x64. A matching `vX.Y.Z` tag runs checks and publishes binaries, checksums and a multi-architecture GHCR image.
