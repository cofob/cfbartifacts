use super::*;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use tempfile::NamedTempFile;

#[derive(Args)]
pub(super) struct Encrypt {
    /// File, directory, multiple paths, or - for stdin. Directories and multiple paths become a tar stream.
    #[arg(required = true)]
    paths: Vec<PathBuf>,
    /// Public key file or public HTTPS URL. URLs are recorded in the archive.
    #[arg(long, env = "CFBARTIFACTS_PGP_KEY")]
    key: String,
    /// Full OpenPGP primary fingerprint, verified independently.
    #[arg(long, env = "CFBARTIFACTS_PGP_RECIPIENT", value_parser = fingerprint)]
    recipient: String,
    /// Upload as project/name. The destination and description remain visible.
    #[arg(long, conflicts_with_all = ["output","ticket_stdin"])]
    pub to: Option<String>,
    /// Write ciphertext locally without signing in or uploading.
    #[arg(short, long, conflicts_with = "ticket_stdin")]
    pub output: Option<PathBuf>,
    /// Upload through signed S3 URLs.
    #[arg(long, requires = "to")]
    direct: bool,
    #[arg(long, requires = "to")]
    description: Option<String>,
    /// Skip entries by name when packing directories.
    #[arg(long)]
    exclude: Vec<String>,
}

fn fingerprint(input: &str) -> std::result::Result<String, String> {
    let fp = input.split_ascii_whitespace().collect::<String>().to_ascii_uppercase();
    if matches!(fp.len(), 40 | 64) && fp.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(fp)
    } else {
        Err("Provide a full primary fingerprint (40 or 64 hex digits)".into())
    }
}

fn gpg(dir: &Path) -> Command {
    let mut cmd = Command::new("gpg");
    cmd.env("GNUPGHOME", dir)
        .env_remove("CFBARTIFACTS_TOKEN")
        .args([
            "--no-options",
            "--batch",
            "--no-tty",
            "--no-autostart",
            "--no-auto-key-locate",
            "--no-auto-key-retrieve",
        ])
        .arg("--homedir")
        .arg(dir)
        .stdin(Stdio::null());
    cmd
}

impl Encrypt {
    fn stdin(&self) -> bool {
        self.paths.len() == 1 && self.paths[0] == Path::new("-")
    }

    fn location(&self) -> Result<Option<Url>> {
        if !self.key.contains("://") {
            return Ok(None);
        }
        let u = Url::parse(&self.key)?;
        ensure!(
            u.scheme() == "https"
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none(),
            "Use a public HTTPS key URL without credentials, query or fragment"
        );
        Ok(Some(u))
    }

    async fn keyring(&self) -> Result<tempfile::TempDir> {
        let home = tempfile::tempdir()?;
        let keyfile = home.path().join("public.pgp");
        const LIMIT: u64 = 4 * 1024 * 1024;
        let mut output = fs::File::create(&keyfile)?;
        if let Some(url) = self.location()? {
            let mut response = http()?.get(url).timeout(Duration::from_secs(30)).send().await?.error_for_status()?;
            ensure!(response.status().is_success(), "Use the final public key URL");
            let mut size = 0;
            while let Some(chunk) = response.chunk().await? {
                size += chunk.len() as u64;
                ensure!(size <= LIMIT, "Public key exceeds 4 MiB");
                output.write_all(&chunk)?;
            }
        } else {
            let mut file = fs::File::open(&self.key)?.take(LIMIT + 1);
            ensure!(io::copy(&mut file, &mut output)? <= LIMIT, "Public key exceeds 4 MiB");
        }
        drop(output);
        let imported =
            gpg(home.path()).arg("--import").arg(keyfile).output().context("Install GnuPG 2 (gpg) on the client")?;
        ensure!(imported.status.success(), "Could not import the OpenPGP public key");
        let list = gpg(home.path()).args(["--with-colons", "--fingerprint", "--list-keys"]).output()?;
        ensure!(list.status.success(), "Cannot inspect the OpenPGP keyring");
        let mut primary = false;
        for line in std::str::from_utf8(&list.stdout)?.lines() {
            let mut fields = line.split(':');
            match fields.next() {
                Some("pub") => primary = true,
                Some("sub") => primary = false,
                Some("fpr") if primary && fields.nth(8) == Some(&self.recipient) => return Ok(home),
                _ => {}
            }
        }
        bail!("Primary fingerprint mismatch. No data encrypted or uploaded")
    }

    async fn seal(&self, dir: &Path) -> Result<(NamedTempFile, &'static str)> {
        let stdin = self.stdin();
        let archive = !stdin && (self.paths.len() > 1 || self.paths[0].is_dir());
        let files = if stdin { vec![] } else { files::collect(&self.paths, &self.exclude)? };
        ensure!(files.windows(2).all(|p| p[0].1 != p[1].1), "Duplicate paths inside encrypted archive");
        let home = self.keyring().await?;
        let out = NamedTempFile::new_in(dir)?;
        // Pipe plaintext so that neither the input name nor a plaintext tar file reaches disk.
        let mut child = gpg(home.path())
            .args([
                "--no-encrypt-to",
                "--trust-model",
                "always",
                "--recipient",
                &self.recipient,
                "--output",
                "-",
                "--encrypt",
            ])
            .stdin(Stdio::piped())
            .stdout(out.reopen()?)
            .spawn()?;
        let result = (|| -> Result<()> {
            let mut pipe = child.stdin.take().context("Missing GnuPG input")?;
            if archive {
                let mut tar = tar::Builder::new(pipe);
                for (path, name) in files {
                    tar.append_file(name, &mut fs::File::open(path)?)?;
                }
                tar.finish()?;
            } else if stdin {
                io::copy(&mut io::stdin().lock(), &mut pipe)?;
            } else {
                io::copy(&mut fs::File::open(&files[0].0)?, &mut pipe)?;
            }
            Ok(())
        })();
        let status = child.wait()?;
        result?;
        ensure!(status.success() && out.as_file().metadata()?.len() > 0, "OpenPGP encryption failed");
        Ok((out, if archive { "archive.tar.gpg" } else { "data.gpg" }))
    }

    pub(super) async fn local(&self, path: &Path) -> Result<Value> {
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        ensure!(!path.exists(), "Output already exists");
        let (file, _) = self.seal(dir).await?;
        file.persist_noclobber(path)?;
        Ok(json!({"output":path,"recipient":self.recipient,"encrypted":true}))
    }

    pub(super) async fn upload(&self, o: &Opt, c: &Client) -> Result<Value> {
        let work = home()?.join("transfers");
        fs::create_dir_all(&work)?;
        let mut pending = None;
        let scoped;
        let c = if o.ticket_stdin {
            ensure!(!self.stdin(), "stdin is reserved for the ticket");
            c
        } else {
            let dest = c.target(self.to.as_deref().context("Use --to project/name, --output FILE or --ticket-stdin")?);
            let (project, name) = dest.split_once('/').context("Specify --to project/name")?;
            ensure!(slug(project) && slug(name), "Specify --to project/name");
            if o.interactive() && !o.yes {
                ensure!(!self.stdin(), "Use --yes to read from stdin in a terminal");
                o.confirm(&format!("Encrypt for {} and upload to {dest}?", self.recipient))?;
            }
            let (file, label) = self.seal(&work).await?;
            let preparation = json!({
                "project": project, "name": name, "title": name,
                "description": self.description, "storage": "files",
                "direct": self.direct, "encryption": self.metadata(label)?,
            });
            let tx = c.api("prepare_upload", preparation).await?;
            pending = Some((file, label));
            scoped = c.ticket(&tx);
            &scoped
        };
        let t = c.post("/transfer/status", json!({})).await?;
        let id = s(&t, "id");
        ensure!(
            slug(id) && t["direction"] == "upload" && t["storage"] == "files",
            "Encryption requires a files upload ticket"
        );
        if t["status"] == "complete" {
            return Ok(t);
        }
        let dir = work.join(id);
        fs::create_dir_all(&dir)?;
        let state_path = dir.join("state.json");
        let state = if o.ticket_stdin && state_path.exists() {
            let saved: Value = serde_json::from_slice(&fs::read(&state_path)?)?;
            ensure!(
                saved["server"] == c.url && saved["encryption"]["key_id"] == self.recipient,
                "Encrypted transfer mismatch"
            );
            saved
        } else {
            ensure!(t["status"] == "pending", "Missing local ciphertext. Start a new transfer");
            let (file, label) = match pending {
                Some(p) => p,
                None => self.seal(&dir).await?,
            };
            let path = dir.join(label);
            file.persist_noclobber(&path)?;
            let path = path.canonicalize()?;
            let info = files::info(&path, label)?;
            let state =
                json!({"server":c.url,"paths":[path],"files":[info],"entries":[],"encryption":self.metadata(label)?});
            write_private(&state_path, &serde_json::to_vec(&state)?)?;
            state
        };
        files::perform(o, c, None, None, false, Some(state), o.ticket_stdin).await
    }

    fn metadata(&self, label: &str) -> Result<Value> {
        let instructions = if label == "data.gpg" {
            "Decrypt data.gpg with gpg --decrypt"
        } else {
            "Decrypt archive.tar.gpg, then extract the tar archive"
        };
        Ok(json!({
            "algorithm": "OpenPGP", "key_id": self.recipient,
            "key_location": self.location()?.map(|u|u.to_string()).unwrap_or_else(||"local public key".into()),
            "instructions": instructions,
        }))
    }
}
