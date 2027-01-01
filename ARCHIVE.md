# Archive format and transfer protocol

The server owns a prefix in one bucket. Set an empty prefix to use the root. Paths in the following examples are relative to that prefix. Avoid editing objects in place while the service is running.

```text
projects/music/project.json
projects/music/artifacts/build/artifact.json
projects/music/artifacts/build/versions/2027-01-01T120000Z-<id>/version.json
projects/music/artifacts/build/versions/2027-01-01T120000Z-<id>/files/output/app.apk
projects/music/artifacts/source/versions/<base>/version.json
projects/music/artifacts/source/versions/<base>/full.tar.zst
projects/music/artifacts/source/versions/<base>/snapshot.snar
projects/music/artifacts/source/versions/<next>/version.json
projects/music/artifacts/source/versions/<next>/incremental.tar.zst
projects/music/artifacts/source/versions/<next>/snapshot.snar
_cfbartifacts/{clients,connections,uploads,approvals,events,shares}/<id>.json
```

All server records have integer `schema: 1`. The catalog reads only these locations. A data file named version.json under files/ is ordinary data. A version is committed when version.json exists. A partially uploaded prefix may contain files without this record. Leave the staging objects and unfinished multipart operations intact if a transfer may need to resume. Aborting an upload requests cancellation of its outstanding multipart operations. There is no automatic garbage collection of already assembled orphan objects.

The version ID is its directory name. Use the numeric `number` field for ordering within the artifact. Times of submission, start and completion are UTC RFC 3339 strings. Ticket and grant expiry times are Unix seconds. Version records identify the connection with `actor`, `source` and `connector`. The uploader supplies the `meta` object. An example file for `upload --metadata metadata.json` follows.

```json
{
  "title": "Projector test run",
  "description": "Startup logs and a screenshot after reconnecting.",
  "contents": "The log starts at boot. The image shows the final state.",
  "tags": ["projector", "android"],
  "created_at": "2027-01-01T11:30:00Z",
  "repository": "music",
  "branch": "main",
  "commit": "abc123",
  "task": "Issue 12",
  "encryption": {
    "algorithm": "age",
    "key_id": "archive-2027",
    "key_location": "Personal vault / Backups",
    "instructions": "Use the archive identity to decrypt the log."
  },
  "custom": {"device": "projector-2"}
}
```

Other accepted metadata include `summary`, `links`, `harness`, `model` and `session`. Omit unknown fields. The service records encryption details. Use [cfbartifacts encrypt](GUIDE.md#openpgp) for client-side encryption. Keep actual keys out of every record. Protect the bucket, its backups, local index, working directory and configuration as private data.

## Recovery without cfbartifacts

Copy the entire prefix, including previous versions. Keep the original key structure. Example with the AWS CLI and a trusted local recovery directory:

```sh
aws s3 sync s3://my-bucket/my-prefix/ ./archive/
cd archive
jq '{number, storage, parent, meta, files}' projects/music/artifacts/build/versions/*/version.json
```

- **files**. Copy the selected version's files/ directory. Paths are relative to the selected source directory.
- **files-dedup**. Each `files[]` entry contains a relative destination `path`, byte `size`, `sha256` and physical `key`. Resolve the key relative to the archive root. The key can point to an older version of the same artifact. A single lookup is sufficient.
- **tar-zst**. Decompress full.tar.zst into an empty directory with GNU tar.
- **tar-zst-incremental**. Follow `parent` back to the base. Apply the full archive and then each incremental archive in chronological order. Each snapshot.snar is a GNU tar working snapshot for creating the next backup. Extraction does not need it. Older layers can contain files deleted later.

For a trusted archive, the following commands restore a two-layer backup:

```sh
mkdir restore
zstd -dc projects/music/artifacts/source/versions/"$BASE_ID"/full.tar.zst \
  | tar --extract --incremental --no-same-owner --no-same-permissions -C restore
zstd -dc projects/music/artifacts/source/versions/"$NEXT_ID"/incremental.tar.zst \
  | tar --extract --incremental --no-same-owner --no-same-permissions -C restore
```

Set BASE_ID and NEXT_ID to the version directory names first. GNU tar incremental extraction removes entries to reproduce the recorded tree. Use an isolated empty destination. Treat archives from untrusted clients as untrusted input. Extract them in an isolated environment.

For manual file recovery verify SHA-256 against the recorded value. A multipart ETag is used for transfer coordination. Each file has a `verified` flag indicating whether the service checked its bytes at commit time. A digest claimed by a direct client can be checked later with `cfbartifacts verify PROJECT/NAME` or `cfbartifacts-server verify` for the whole archive.

## Recovery of the service

Stop the old writer. Restore all objects and point a new server at the same prefix and issuer with the same owner subject. Start with an empty data directory. On startup the service lists S3 and loads the JSON records. SQLite caches catalog data by ETag and indexes it with FTS5. Credentials and policies are read from S3 on startup. A new browser sign-in or OAuth handshake is necessary for in-flight sign-in attempts lost during restart. Content tickets and granted sessions persist until revocation or expiry.

Changing the OIDC issuer or owner invalidates existing authenticated connections. Public links have independent lifetimes. To rebuild after an external import, use Storage in the admin UI. Offline `cfbartifacts-server sync` and `cfbartifacts-server reindex` use the server configuration. Avoid sharing the same cache directory between processes. Back up the entire bucket including the service prefix. Restoring an old backup can also restore old grants and links.

## HTTP tickets

The owner CLI uses JSON POST requests under /api/. MCP clients operate through /mcp. Both use the same project policy checks and issue bounded transfer tickets. The following requests use the opaque ticket as a bearer token. No personal login is required for these requests.

1. POST `/transfer/status` with `{}`. The reply pins the direction, version or destination, storage mode and expiry. For an incremental upload, GET `/transfer/files/0` obtains the authorized parent snapshot.
2. On a pending upload POST `/transfer/manifest` with `{"files":[{"path":"file.bin","size":123,"sha256":"<64 hex digits>"}]}`. Use the names above for an archive and its snapshot. The optional `entries` array lists source paths and sizes for search.
3. Upload each missing part by PUT to `/transfer/files/{file_index}/{part_number}`. File indices start at zero and part numbers start at one. Use the exact Content-Length. The reply to status includes each file's `part_size`, `done` and the map of accepted part numbers to ETags. The last part can be smaller.
4. POST `/transfer/finish` with `{}` after all parts arrive. For cancellation POST `/transfer/cancel`. For downloads use GET `/transfer/files/{file_index}` and the HTTP Range header.
5. For a direct ticket POST `/transfer/sign` with `{"index":0,"part":1}` for upload or `{"index":0}` for download. Use the returned URL and headers with PUT or GET. Keep the ticket on the service origin. Never forward its bearer token to S3.

Example for an approved single-file download:

```sh
curl -f -H "Authorization: Bearer $TICKET" -C - \
  "$SERVER/transfer/files/0" -o file.bin
```

JSON requests are limited to 16 MiB. For trees with very large file counts, split them into several artifacts. The single service instance serializes catalog changes and finalization. Hashing large proxied objects can delay other catalog operations. Direct transfers avoid the readback. The server does not poll S3 for external changes.
