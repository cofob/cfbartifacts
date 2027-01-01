"""Run with the mock issuer and a disposable bucket only."""

import hashlib
import http.cookiejar
import json
import os
import subprocess
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

base = os.environ["CFBARTIFACTS_PUBLIC_URL"]
assert base.startswith("http://127.0.0.1:")
client = urllib.request.build_opener(
    urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar())
)
bin = os.environ.get("BINARY", "target/debug/cfbartifacts")


def http(path, data=None, token=None, form=False, status=200, raw=False):
    headers = {}
    if token:
        headers["Authorization"] = "Bearer " + token
    if data is not None:
        headers["Content-Type"] = (
            "application/x-www-form-urlencoded" if form else "application/json"
        )
        data = (urllib.parse.urlencode(data) if form else json.dumps(data)).encode()
    try:
        r = client.open(urllib.request.Request(base + path, data, headers))
    except urllib.error.HTTPError as ex:
        r = ex
    body = r.read()
    assert r.status == status, (path, r.status, body[:300])
    return body if raw else json.loads(body)


def api(op, **kw):
    return http("/api/" + op, kw)


def cli(*args):
    return json.loads(subprocess.check_output([bin, "--json", *args]))


def login():
    http("/auth/login?return_to=/health", raw=True)
    assert api("whoami")["kind"] == "web"
    proc = subprocess.Popen(
        [bin, "login", base, "--device", "--file"],
        stderr=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    )
    assert "Open" in proc.stderr.readline()
    code = proc.stderr.readline().strip().split()[-1]
    assert api("consent", code=code)["kind"] == "cli"
    api("decide", code=code, allow=True)
    out, err = proc.communicate(timeout=18)
    assert not proc.returncode, (out, err)
    assert cli("whoami")["kind"] == "cli"


def grant(policy):
    redir = "http://127.0.0.1:19473/mcp"
    c = http(
        "/oauth/register",
        {"client_name": "Test harness", "redirect_uris": [redir]},
        status=201,
    )
    verifier = "secret" * 9
    import base64

    challenge = (
        base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest())
        .decode()
        .strip("=")
    )
    auth = "/oauth/authorize?" + urllib.parse.urlencode(
        {
            "client_id": c["client_id"],
            "redirect_uri": redir,
            "response_type": "code",
            "state": "state",
            "code_challenge": challenge,
            "code_challenge_method": "S256",
        }
    )
    dest = client.open(base + auth).geturl()
    request = urllib.parse.parse_qs(urllib.parse.urlsplit(dest).query)["request"][0]
    result = api("decide", request=request, allow=True, policy=policy)
    code = urllib.parse.parse_qs(urllib.parse.urlsplit(result["redirect"]).query)[
        "code"
    ][0]
    t = http(
        "/oauth/token",
        {
            "code": code,
            "code_verifier": verifier,
            "redirect_uri": redir,
            "client_id": c["client_id"],
            "grant_type": "authorization_code",
        },
        form=True,
    )
    return t["access_token"]


def mcp(token, tool, fail=False, **args):
    r = http(
        "/mcp",
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": tool, "arguments": args},
        },
        token,
    )["result"]
    assert bool(r.get("isError")) == fail, (tool, r)
    return r.get("structuredContent")


def encrypted(project, inbox):
    import io
    import tarfile

    with tempfile.TemporaryDirectory() as d:
        path = Path(d)
        gpg = ["gpg", "--homedir", d, "--batch", "--quiet", "--no-tty"]
        for name in ("Recipient", "Other"):
            subprocess.run(
                [*gpg, "--pinentry-mode", "loopback", "--passphrase", "",
                 "--quick-gen-key", name + " <" + name + "@example.org>",
                 "future-default", "default", "1d"], check=True,
            )
        listing = subprocess.check_output(
            [*gpg, "--with-colons", "--list-keys", "Recipient"], text=True
        )
        fp, sub = [l.split(":")[9] for l in listing.splitlines() if l.startswith("fpr:")]
        public = path / "pub.asc"
        public.write_bytes(subprocess.check_output([*gpg, "--armor", "--export"]))
        args = ["encrypt", "--key", str(public), "--recipient", fp]
        secret = b"fixture-data-only"
        src = path / "source"
        src.mkdir()
        file = src / "sensitive-name.txt"
        file.write_bytes(secret)
        target = project + "/private"
        for wrong in ("F" * 40, sub, fp[-16:]):
            attempt = subprocess.run(
                [bin, "--json", *args[:-1], wrong, str(file), "--to", target],
                capture_output=True,
            )
            assert attempt.returncode != 0
        assert api("list_artifacts", project=project) == []
        local = path / "offline.gpg"
        subprocess.run([bin, *args, "-", "-o", str(local), "--quiet"], input=secret, check=True)
        assert subprocess.check_output([*gpg, "--decrypt", str(local)]) == secret
        cli(*args, str(file), "--to", target, "--direct")
        v = cli("show", target + "@v1")
        assert v["meta"]["encryption"]["key_id"] == fp
        assert file.name not in str(v) and secret.decode() not in str(v)
        cli("download", target, "-o", str(path / "out"))
        out = path / "out" / "data.gpg"
        assert secret not in out.read_bytes()
        assert subprocess.check_output([*gpg, "--decrypt", str(out)]) == secret
        ticket = mcp(inbox, "prepare_upload", project=project, title="Private", description="Test")
        subprocess.run(
            [bin, *args, "--server", base, "--ticket-stdin", str(src), "--quiet"],
            input=ticket["ticket"], text=True, check=True,
        )
        ref = ticket["artifact"]
        version = cli("show", ref + "@v1")
        assert version["meta"]["encryption"]["key_id"] == fp
        assert file.name not in str(version) and not version["entries"]
        cli("download", ref, "-o", str(path / "out"))
        archive = path / "out" / "archive.tar.gpg"
        with tarfile.open(fileobj=io.BytesIO(subprocess.check_output([*gpg, "--decrypt", str(archive)]))) as t:
            assert t.extractfile(file.name).read() == secret
        print("OpenPGP file, stdin, directory, direct and ticket uploads OK")


def suite():
    import secrets

    p = "demo-" + secrets.token_hex(4)
    cli("project", "create", p, "--title", "Проект")
    actor = grant({p: {"catalog": True, "upload": True, "download": "ask"}})
    inbox = grant({p: {"upload": True, "download": "deny"}})
    for method in ("initialize", "server/discover", "tools/list"):
        result = http("/mcp", {"jsonrpc": "2.0", "id": 1, "method": method}, inbox)["result"]
        if method == "tools/list":
            upload = next(t for t in result["tools"] if t["name"] == "prepare_upload")
            storage = upload["inputSchema"]["properties"]["storage"]
            assert storage["default"] == "files" and "tar-zst" in upload["description"]
            assert all(mode in storage["description"] for mode in storage["enum"])
        else:
            assert "tar-zst" in result["instructions"] and "encrypt" in result["instructions"]
    encrypted(p, inbox)
    ref = p + "/outside"
    location = "Offsite vault, shelf 42"
    count = len(api("transfers"))
    record = dict(project=p, name="outside", title="External export", storage=location)
    version = mcp(actor, "save_fileless", **record)
    assert version["storage"] == "fileless" and version["meta"]["storage"] == location
    assert version["files"] == [] and version["source"] == "mcp" and not version.get("ticket")
    assert mcp(inbox, "save_fileless", **record)["artifact"] != ref
    mcp(actor, "save_fileless", fail=True, **{**record, "storage": " "})
    newer = cli("fileless", "--to", ref, "--storage", "Offsite shelf 43")
    assert newer["number"] == 2 and len(api("transfers")) == count
    assert cli("show", ref)["meta"]["storage"] == "Offsite shelf 43"
    assert cli("show", ref + "@v1")["meta"]["storage"] == location
    assert any(v.get("artifact") == ref for v in cli("search", "Offsite"))
    assert mcp(actor, "list_files", artifact=ref)["fileless"]
    mcp(actor, "prepare_download", artifact=ref, fail=True)
    http("/api/create_share", {"artifact": ref}, status=400)
    print("Fileless versions, storage search and access checks OK")
    assert mcp(inbox, "list_projects")["items"] == []
    mcp(inbox, "get_project", fail=True, project=p)
    mcp(inbox, "save_text", project=p, name="note", text="inbox", title="Inbox")
    target = p + "/note"
    mcp(
        actor,
        "save_text",
        project=p,
        name="note",
        text="private",
        title="Заметка",
        encryption={"key_location": "secret"},
    )
    assert "secret" not in str(mcp(actor, "get_version", artifact=target))
    assert mcp(actor, "search", query="заметка")["items"]
    mcp(inbox, "read_file", artifact=target, path="note.md", fail=True)
    http("/api/whoami", {}, actor, status=401)
    mcp(actor, "archive", artifact=target, fail=True)
    req = mcp(actor, "prepare_download", artifact=target, reason="test", path="note.md")
    assert req["status"] == "pending" and not req.get("ticket")
    link = api("create_share", artifact=target, latest=True)["url"][
        len(base) :
    ].replace("/s/", "/public/")
    assert http(link)["files"][0]["path"] == "note.md"
    mcp(actor, "save_text", project=p, name="note", text="next", title="new version")
    http(link, status=400)
    cli("approve", req["id"], "--yes")
    t = mcp(actor, "approval_status", id=req["id"])
    assert http("/transfer/files/0", token=t["ticket"], raw=True) == b"private"
    http("/transfer/files/1", token=t["ticket"], status=404)
    http("/transfer/sign", {"index": 0}, t["ticket"], status=403)
    with tempfile.TemporaryDirectory() as d:
        result = subprocess.run(
            [bin, "download", "--ticket-stdin", "--server", base, "-o", d, "--json"],
            input=t["ticket"],
            text=True,
            capture_output=True,
            check=True,
        )
        assert json.loads(result.stdout)["verified"]
        assert (Path(d) / "note.md").read_text() == "private"
        upload = mcp(
            inbox,
            "prepare_upload",
            project=p,
            title="Attachment",
            name="note",
            description="Test",
        )
        subprocess.run(
            [
                bin,
                "upload",
                "--server",
                base,
                "--ticket-stdin",
                str(Path(d) / "note.md"),
                "--quiet",
            ],
            input=upload["ticket"],
            text=True,
            check=True,
        )
        assert upload["artifact"] != target
        assert (
            api("read_file", artifact=upload["artifact"], path="note.md")["text"]
            == "private"
        )
        refused = subprocess.run(
            [bin, "download", "--ticket-stdin", "--server", base, "-o", d],
            input=upload["ticket"],
            text=True,
            capture_output=True,
        )
        assert refused.returncode == 1
    api("revoke_connection", id=req["actor"])
    http("/transfer/files/0", token=t["ticket"], status=401)
    print(
        "MCP consent, isolated inbox, approval, version pinning, live link and revocation OK"
    )
    with tempfile.TemporaryDirectory() as d:
        path = Path(d)
        src = path / "tree"
        src.mkdir()
        (src / "one").write_text("one")
        (src / "empty").touch()
        (src / "sub").mkdir()
        (src / "sub/two").write_text("two")
        ref = p + "/files"
        cli("upload", str(src), "--to", ref)
        same = cli("upload", str(src), "--to", ref, "--storage", "files-dedup")
        assert all(f["reused"] for f in same["files"])
        cli("download", ref, "-o", str(path / "restored"))
        assert (path / "restored/sub/two").read_text() == "two"
        ref = p + "/snap"
        (src / "before").mkdir()
        (src / "before/base").write_text("unchanged")
        (src / "large.txt").write_bytes(b"x" * (1024 * 1024 + 7))
        cli("upload", str(src), "--to", ref, "--direct", "--storage", "tar-zst")
        (src / "before").rename(src / "after")
        (src / "one").unlink()
        (src / "sub/two").rename(src / "sub/three")
        (src / "four").write_text("four")
        cli("upload", str(src), "--to", ref, "--storage", "tar-zst-incremental")
        cli("restore", ref, "--direct", "-o", str(path / "recover"))
        subprocess.run(["diff", "-qr", src, path / "recover"], check=True)
        print("Plain, deduplicated and incremental storage with deletes and renames OK")
        archive_browser(ref, path, inbox)


def archive_browser(ref, path, inbox):
    from zipfile import ZipFile

    q = {"artifact": ref, "version": "v2"}
    assert {e["path"] for e in cli("unpack", ref)} == {"empty", "large.txt", "four", "after/base", "sub/three"}
    assert cli("unpack", ref + "@v1", "--path", "one", "--preview")["text"] == "one"
    preview = cli("unpack", ref, "--path", "large.txt", "--preview")
    assert preview["truncated"] and len(preview["text"]) == 1024 * 1024
    http("/archive/download", dict(q, paths=["one"]), status=404)
    http("/archive/download", dict(q, paths=["../four"]), status=400)
    http("/archive/download", dict(q, paths=["four", "four"]), status=400)
    http("/archive/list", q, token=inbox, status=401)
    limited = api("prepare_download", **q, path="snapshot.snar")
    http("/archive/download", {"paths": ["four"]}, token=limited["ticket"], status=403)
    ticket = api("prepare_download", **q)
    subprocess.run(
        [bin, "unpack", "--ticket-stdin", "--server", base, "--path", "after/base",
         "--path", "four", "--path", "sub/three", "-o", str(path / "out.zip")],
        input=ticket["ticket"], text=True, check=True, stdout=subprocess.DEVNULL,
    )
    with ZipFile(path / "out.zip") as z:
        assert {k: z.read(k) for k in z.namelist()} == {"after/base": b"unchanged", "four": b"four", "sub/three": b"two"}
    cli("download", ref + "@v1", "-o", str(path / "raw"))
    standalone = ref + "-standalone"
    cli("upload", str(path / "raw/full.tar.zst"), "--to", standalone)
    args = ["unpack", standalone, "--archive", "full.tar.zst"]
    assert any(e["path"] == "sub/two" for e in cli(*args))
    cli(*args, "--path", "sub/two", "-o", str(path / "single"))
    assert (path / "single").read_bytes() == b"two"
    print("Archive listing, bounded preview, pinned tickets, selective download and ZIP OK")


def multipart():
    project = api("list_projects")[0]["id"]
    payload = b"x" * (32 * 1024 * 1024) + b"last"
    t = api("prepare_upload", project=project, name="part-test", title="Multipart")
    ticket = t["ticket"]
    manifest = {
        "files": [
            {
                "path": "data.bin",
                "sha256": hashlib.sha256(payload).hexdigest(),
                "size": len(payload),
            }
        ]
    }
    http("/transfer/manifest", manifest, ticket)

    def put(n, b):
        req = urllib.request.Request(
            base + "/transfer/files/0/" + str(n),
            b,
            {"Authorization": "Bearer " + ticket},
            method="PUT",
        )
        assert client.open(req).status == 200

    put(1, payload[:-4])
    ticket = api("resume", id=t["id"])["ticket"]
    status = http("/transfer/status", {}, ticket)
    assert list(status["files"][0]["parts"]) == ["1"]
    put(2, payload[-4:])
    assert http("/transfer/finish", {}, ticket)["status"] == "complete"
    get = api("prepare_download", artifact=project + "/part-test")
    req = urllib.request.Request(
        base + "/transfer/files/0",
        headers={
            "Authorization": "Bearer " + get["ticket"],
            "Range": f"bytes={len(payload) - 4}-",
        },
    )
    reply = client.open(req)
    assert reply.status == 206 and reply.read() == b"last"
    print("Multipart resume and Range OK")


def loopback():
    env = dict(os.environ, DISPLAY=":test", BROWSER="/bin/true")
    env.pop("SSH_CONNECTION", None)
    proc = subprocess.Popen(
        [bin, "login", base, "--file", "--profile", "desktop"],
        env=env,
        stderr=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    )
    try:
        url = proc.stderr.readline().strip().split()[-1]
        assert url.startswith(base + "/oauth/authorize?")
        dest = client.open(url).geturl()
        request = urllib.parse.parse_qs(urllib.parse.urlsplit(dest).query)["request"][0]
        assert api("consent", request=request)["kind"] == "cli"
        redirect = api("decide", request=request, allow=True)["redirect"]
        assert redirect.startswith("http://127.0.0.1:")
        client.open(redirect).read()
        out, err = proc.communicate(timeout=10)
        assert not proc.returncode, (out, err)
        assert cli("whoami", "--profile", "desktop")["kind"] == "cli"
        cli("logout", "--profile", "desktop")
    finally:
        if proc.poll() is None:
            proc.kill()


if __name__ == "__main__":
    login()
    loopback()
    print("OIDC, loopback and device login OK")
    suite()
    multipart()
