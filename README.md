# cfbartifacts

A self-hosted archive for project files and AI agents. The compact `cfbartifacts` CLI connects to `cfbartifacts-server`, which includes MCP and the web console. Files, versions and JSON metadata live in S3. SQLite caches the search index.

## CLI

[Download a release](https://github.com/cofob/cfbartifacts/releases/latest), verify it against `SHA256SUMS` and put it on your PATH as `cfbartifacts`. Replace the URL below with your server.

```sh
cfbartifacts login https://artifacts.example.com
cfbartifacts project create demo
cfbartifacts upload ./build --to demo/release
cfbartifacts fileless --to demo/export --storage 'Offsite backup, shelf 42'
cfbartifacts search release --project demo
cfbartifacts download demo/release@v1 -o restored
```

Upload to the same name to create a new version. Use `login <url> --device` over SSH and `resume <transfer-id>` after an interrupted transfer.

For many small files, use `upload ./build --to demo/release --storage tar-zst`. [Browse the snapshot](GUIDE.md#browse-an-archive) in the web console or run `cfbartifacts unpack demo/release` to list its contents.

## Encrypt before uploading

Install GnuPG 2 and set `FINGERPRINT` to the recipient’s independently verified full primary fingerprint. Use a public key file or an HTTPS URL.

```sh
cfbartifacts encrypt ./private --key public.asc --recipient "$FINGERPRINT" --to demo/backup
```

Use `-o backup.gpg` instead of `--to demo/backup` to [encrypt locally](GUIDE.md#openpgp). Keep secrets out of artifact names and descriptions.

## MCP

Connect to `https://artifacts.example.com/mcp` over Streamable HTTP. Choose projects and [permissions](GUIDE.md#mcp) in the browser. The default Contributor role lets agents upload files and requires approval for downloads.

## Self-hosting

Start with a private S3 bucket, an OIDC client and an HTTPS proxy. Follow the [server guide](GUIDE.md#run-a-server) for binary, Docker and NixOS setup.

[CLI guide](GUIDE.md#cli) · [Storage and recovery](ARCHIVE.md) · [Development](GUIDE.md#development)
