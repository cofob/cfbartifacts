use super::*;

#[derive(Args)]
pub(super) struct Unpack {
    /// Project/name[@version]. Omit when using --ticket-stdin.
    artifact: Option<String>,
    /// Path of a .tar.zst or .tzst inside a files version.
    #[arg(long)]
    archive: Option<String>,
    /// Member to save. Repeat to receive a ZIP. Omit to list members.
    #[arg(long)]
    path: Vec<String>,
    /// Output file. Never overwrites an existing path.
    #[arg(short, long, conflicts_with = "preview")]
    output: Option<PathBuf>,
    /// Print up to 1 MiB of a single UTF-8 member.
    #[arg(long)]
    preview: bool,
}

impl Unpack {
    pub(super) async fn run(&self, c: &Client, ticket: bool) -> Result<Value> {
        let mut args = json!({"archive":self.archive,"paths":self.path,"preview":self.preview});
        if ticket {
            ensure!(self.artifact.is_none(), "A ticket pins the version. Omit the artifact");
        } else {
            let target = c.target(self.artifact.as_deref().context("Specify project/name[@version]")?);
            let (name, version) = target.rsplit_once('@').unwrap_or((&target, "latest"));
            args["artifact"] = json!(name);
            args["version"] = json!(version);
        }
        if self.path.is_empty() {
            ensure!(self.output.is_none() && !self.preview, "Select a member with --path");
            return Ok(c.post("/archive/list", args).await?["entries"].take());
        }
        ensure!(self.preview || self.output.is_some(), "Specify -o FILE (ZIP for multiple members) or --preview");
        ensure!(!self.preview || self.path.len() == 1, "Preview one file");
        let mut res =
            c.http.post(format!("{}/archive/download", c.url)).bearer_auth(&c.token).json(&args).send().await?;
        if !res.status().is_success() {
            return decode(res).await;
        }
        if self.preview {
            let truncated = res.headers().get("x-preview-truncated").is_some_and(|v| v == "true");
            let mut data = Vec::new();
            while let Some(chunk) = res.chunk().await? {
                ensure!(data.len() + chunk.len() <= 1 << 20, "Preview exceeds 1 MiB");
                data.extend_from_slice(&chunk);
            }
            if truncated
                && let Err(e) = std::str::from_utf8(&data)
                && e.error_len().is_none()
            {
                data.truncate(e.valid_up_to());
            }
            let text = String::from_utf8(data).context("Not UTF-8. Download with -o")?;
            ensure!(!text.contains('\0'), "Binary file. Download with -o");
            let text: String = text.chars().filter(|ch| !ch.is_control() || matches!(ch, '\t' | '\n')).collect();
            if truncated {
                eprintln!("Preview limited to 1 MiB");
            }
            return Ok(json!({"text":text,"truncated":truncated}));
        }
        let path = self.output.as_ref().context("Specify -o FILE")?;
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
        let expected = res.content_length();
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        while let Some(chunk) = res.chunk().await? {
            tmp.write_all(&chunk)?;
        }
        let size = tmp.as_file().metadata()?.len();
        ensure!(expected.is_none_or(|n| size == n), "Incomplete download");
        tmp.persist_noclobber(path)?;
        Ok(json!({"output":path,"size":size,"members":self.path.len()}))
    }
}
