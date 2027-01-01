use anyhow::{Context, Result, bail, ensure};
use cfbartifacts_common::*;
use clap::{Args, CommandFactory, Parser, Subcommand};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, IsTerminal, Write},
    path::PathBuf,
    time::Duration,
};
use url::Url;
mod encrypt;
mod files;
mod login;
mod unpack;

#[derive(Parser)]
#[command(version, about = "Command line client for cfbartifacts", arg_required_else_help = true)]
struct Opt {
    #[arg(long, global = true, default_value = "default", env = "CFBARTIFACTS_PROFILE")]
    profile: String,
    #[arg(long, global = true)]
    server: Option<String>,
    /// Read an operation ticket from stdin. Never open a personal profile.
    #[arg(long, global = true)]
    ticket_stdin: bool,
    #[arg(long, global = true)]
    json: bool,
    #[arg(long, global = true)]
    quiet: bool,
    #[arg(long, global = true)]
    no_color: bool,
    #[arg(long, global = true)]
    non_interactive: bool,
    #[arg(long, global = true, short = 'y')]
    yes: bool,
    #[command(subcommand)]
    cmd: Cmd,
}
#[derive(Subcommand)]
enum Cmd {
    /// Browse a tar.zst or extract selected files (ZIP for multiple paths)
    Unpack(unpack::Unpack),
    /// Verify a remote artifact
    Verify { artifact: String },
    /// Sign in on this computer or via device code
    Login {
        url: Option<String>,
        #[arg(long)]
        device: bool,
        #[arg(long)]
        file: bool,
        #[arg(long)]
        session: bool,
    },
    /// Revoke the current profile and remove its credentials
    Logout,
    /// Show the current connection
    Whoami,
    /// List profiles, switch servers or check the current sign-in
    #[command(subcommand)]
    Auth(Auth),
    /// List active projects
    Projects,
    /// Create a project or edit its description
    #[command(subcommand)]
    Project(Project),
    /// Remember the current project in this profile
    Use { project: String },
    /// List artifacts in a project
    Ls {
        project: Option<String>,
        #[arg(long)]
        archived: bool,
    },
    /// Search descriptions, tags and paths
    Search {
        query: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        tag: Option<String>,
    },
    /// Read artifact metadata or a version manifest
    Show { artifact: String },
    /// List immutable versions
    Versions { artifact: String },
    /// List stored files and archive entries
    Files { artifact: String },
    /// Print a UTF-8 file up to 256 KiB
    Cat { artifact: String, path: String },
    /// Add files or a directory as an immutable version
    Upload(Upload),
    /// Record an artifact stored elsewhere without uploading files
    Fileless {
        #[arg(long)]
        to: String,
        /// External location or retrieval instructions visible in the catalog
        #[arg(long)]
        storage: String,
        #[command(flatten)]
        meta: Meta,
    },
    /// Encrypt locally with GnuPG and upload ciphertext, or save it with -o
    Encrypt(encrypt::Encrypt),
    /// Download the stored files, including archive layers
    Download(Download),
    /// Reconstruct the selected version in an empty directory
    Restore(Download),
    /// Edit the artifact description and tags
    Edit {
        artifact: String,
        #[command(flatten)]
        meta: Meta,
    },
    /// Append one or more tags
    Tag {
        artifact: String,
        #[arg(required = true)]
        tags: Vec<String>,
    },
    /// Hide an artifact from the active catalog
    Archive { artifact: String },
    /// Restore an artifact to the active catalog
    Unarchive { artifact: String },
    /// List transfers started by this connection
    Transfers,
    /// Continue an interrupted transfer on this computer
    Resume { id: String },
    /// Abort a pending multipart upload
    Cancel { id: String },
    /// Publish, review or revoke a link
    #[command(subcommand)]
    Share(Share),
    /// List download requests
    Approvals,
    /// Inspect the exact selection before approving
    #[command(subcommand)]
    Approval(Approval),
    /// Allow one transfer
    Approve { id: String },
    /// Reject a download request
    Deny { id: String },
    /// Generate a shell completion script
    Completions { shell: clap_complete::Shell },
}
#[derive(Subcommand)]
enum Approval {
    Show { id: String },
}
#[derive(Subcommand)]
enum Share {
    Create {
        artifact: String,
        #[arg(long)]
        latest: bool,
        #[arg(long)]
        file: Option<String>,
        #[arg(long)]
        expires: Option<String>,
        #[arg(long)]
        description: Option<String>,
    },
    List,
    Revoke {
        id: String,
    },
    Publish {
        artifact: String,
        id: String,
    },
}
#[derive(Subcommand)]
enum Auth {
    List,
    Status,
    Switch { profile: String },
}
#[derive(Subcommand)]
enum Project {
    Create {
        name: String,
        #[command(flatten)]
        meta: Meta,
    },
    Edit {
        name: String,
        #[command(flatten)]
        meta: Meta,
    },
    Show {
        name: String,
    },
}
#[derive(Args, Default)]
struct Meta {
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    description: Option<String>,
    #[arg(long)]
    tag: Vec<String>,
    #[arg(long)]
    editor: bool,
    #[arg(long)]
    metadata: Option<PathBuf>,
}
impl Meta {
    fn value(&self) -> Result<Value> {
        let mut v = if let Some(path) = &self.metadata { serde_json::from_slice(&fs::read(path)?)? } else { json!({}) };
        ensure!(v.is_object(), "Expected metadata JSON object");
        if let Some(t) = &self.title {
            v["title"] = json!(t)
        }
        if let Some(d) = &self.description {
            v["description"] = json!(d)
        }
        if self.editor {
            let tmp = tempfile::Builder::new().suffix(".md").tempfile()?;
            fs::write(tmp.path(), s(&v, "description"))?;
            ensure!(
                std::process::Command::new(std::env::var("EDITOR").unwrap_or("vi".into()))
                    .arg(tmp.path())
                    .status()?
                    .success(),
                "Editor failed"
            );
            v["description"] = json!(fs::read_to_string(tmp.path())?)
        }
        if !self.tag.is_empty() {
            v["tags"] = json!(self.tag)
        }
        Ok(v)
    }
}
#[derive(Args)]
struct Upload {
    #[arg(required = true)]
    paths: Vec<PathBuf>,
    /// Project and stable artifact name, e.g. music/build
    #[arg(long)]
    to: Option<String>,
    #[arg(long)]
    storage: Option<String>,
    #[arg(long)]
    exclude: Vec<String>,
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    direct: bool,
    #[command(flatten)]
    meta: Meta,
}
#[derive(Args)]
struct Download {
    artifact: Option<String>,
    #[arg(long)]
    version: Option<String>,
    #[arg(short, long)]
    output: Option<PathBuf>,
    #[arg(long)]
    file: Option<String>,
    #[arg(long)]
    direct: bool,
}
fn prompt(label: &str, default: &str) -> Result<String> {
    eprint!("{label} [{default}] ");
    io::stderr().flush()?;
    let mut v = String::new();
    ensure!(io::stdin().read_line(&mut v)? > 0, "Input closed");
    Ok(if v.trim().is_empty() { default.to_owned() } else { v.trim().to_owned() })
}
fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    fs::create_dir_all(dir)?;
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(bytes)?;
    f.persist(path)?;
    Ok(())
}
fn home() -> Result<PathBuf> {
    if let Some(v) = std::env::var_os("CFBARTIFACTS_HOME") {
        return Ok(v.into());
    }
    Ok(directories::ProjectDirs::from("dev", "cofob", "cfbartifacts").context("No home directory")?.config_dir().into())
}
struct Client {
    url: String,
    token: String,
    http: reqwest::Client,
    project: String,
}
impl Client {
    async fn post(&self, path: &str, payload: Value) -> Result<Value> {
        let req = self.http.post(format!("{}{path}", self.url)).bearer_auth(&self.token).json(&payload);
        decode(req.send().await?).await
    }
    async fn api(&self, op: &str, v: Value) -> Result<Value> {
        self.post(&format!("/api/{op}"), v).await
    }
    fn target(&self, name: &str) -> String {
        if self.project.is_empty() || name.contains('/') { name.into() } else { format!("{}/{name}", self.project) }
    }
    fn ticket(&self, t: &Value) -> Self {
        Self { url: self.url.clone(), token: s(t, "ticket").into(), http: self.http.clone(), project: String::new() }
    }
}
async fn decode(res: reqwest::Response) -> Result<Value> {
    let status = res.status();
    let body = res.text().await?;
    let value: Value = serde_json::from_str(&body).with_context(|| format!("Unexpected reply ({status})"))?;
    ensure!(status.is_success(), "{status} {}", s(&value, "error"));
    Ok(value)
}
impl Opt {
    fn interactive(&self) -> bool {
        !self.non_interactive
            && !self.json
            && !self.ticket_stdin
            && io::stdin().is_terminal()
            && io::stderr().is_terminal()
    }
    fn confirm(&self, question: &str) -> Result<()> {
        ensure!(
            self.yes || self.interactive() && prompt(question, "n")?.eq_ignore_ascii_case("y"),
            "Confirmation required. Use --yes"
        );
        Ok(())
    }
    fn print(&self, v: Value) {
        if self.json {
            println!("{v}");
            return;
        }
        if self.quiet {
            return;
        }
        if let Some(text) = v.as_str() {
            println!("{text}");
            return;
        }
        if let Some(text) = v["text"].as_str() {
            print!("{text}");
            return;
        }
        if v["status"] == "complete" && v["direction"] == "upload" {
            let bytes = arr(&v, "files").iter().filter_map(|f| f["size"].as_u64()).sum::<u64>();
            println!(
                "Saved {}@{} · {} files · {}",
                s(&v, "artifact"),
                s(&v, "version"),
                arr(&v, "files").len(),
                indicatif::HumanBytes(bytes)
            );
            return;
        }
        if v["verified"] == true {
            println!("Verified {} files · {}", v["files"], s(&v, "output"));
            return;
        }
        if v["url"].is_string() && matches!(self.cmd, Cmd::Share(_)) {
            println!("{}\nSave the link now. Only its hash is stored.", s(&v, "url"));
            return;
        }
        if v["storage"].is_string() && v["status"] == "Signed in" {
            println!(
                "Signed in to {} · {} ({})\nRun cfbartifacts projects to get started.",
                s(&v, "server"),
                s(&v, "profile"),
                s(&v, "storage")
            );
            return;
        }
        if let Some(list) = v.as_array() {
            if list.is_empty() {
                println!("No results");
                return;
            }
            let width =
                std::env::var("COLUMNS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(100).clamp(50, 200);
            let hdr = format!("{:34} {:10} {}", "NAME / ID", "STATE", "DETAILS");
            if io::stdout().is_terminal() && !self.no_color && std::env::var_os("NO_COLOR").is_none() {
                println!("\x1b[1m{hdr}\x1b[0m")
            } else {
                println!("{hdr}")
            }
            for row in list {
                let name = ["id", "path", "name"]
                    .iter()
                    .map(|k| s(row, k))
                    .find(|x| !x.is_empty())
                    .unwrap_or(row.as_str().unwrap_or(""));
                let state = if row["number"].is_number() {
                    format!("v{}", row["number"])
                } else if row["latest"].is_number() {
                    format!("v{}", row["latest"])
                } else if row["size"].is_number() {
                    format!("{}", indicatif::HumanBytes(row["size"].as_u64().unwrap_or(0)))
                } else {
                    s(row, "status").to_string()
                };
                let detail = [
                    s(row, "artifact"),
                    s(&row["meta"], "title"),
                    s(row, "title"),
                    s(row, "reason"),
                    s(row, "connector"),
                    s(row, "version"),
                    s(row, "completed"),
                    s(row, "updated"),
                ]
                .join(" ");
                println!("{name:34} {state:10} {}", detail.trim().chars().take(width - 46).collect::<String>())
            }
        } else {
            println!("{}", serde_json::to_string_pretty(&v).unwrap())
        }
    }
}
pub async fn run() -> Result<()> {
    let mut o = Opt::parse();
    if let Cmd::Upload(u) = &o.cmd
        && u.dry_run
    {
        o.print(files::preview(u)?);
        return Ok(());
    }
    if let Cmd::Encrypt(e) = &o.cmd {
        if let Some(path) = &e.output {
            o.print(e.local(path).await?);
            return Ok(());
        }
        ensure!(o.ticket_stdin || e.to.is_some(), "Specify --to project/name, --output FILE or --ticket-stdin");
    }
    if o.ticket_stdin {
        ensure!(
            matches!(o.cmd, Cmd::Unpack(_) | Cmd::Upload(_) | Cmd::Encrypt(_) | Cmd::Download(_) | Cmd::Restore(_)),
            "Ticket requires upload or download"
        );
        let url = login::origin(o.server.as_deref().context("Ticket requires --server")?)?;
        let mut token = String::new();
        io::stdin().read_line(&mut token)?;
        let t = Client { url, token: token.trim().to_owned(), http: http()?, project: String::new() };
        let out =
            if let Cmd::Unpack(u) = &o.cmd { u.run(&t, true).await? } else { files::execute(&o, &t, true).await? };
        o.print(out);
        return Ok(());
    }
    if let Cmd::Completions { shell } = &o.cmd {
        clap_complete::generate(*shell, &mut Opt::command(), "cfbartifacts", &mut io::stdout());
        return Ok(());
    }
    if o.profile == "default"
        && !std::env::args_os().any(|arg| arg == "--profile" || arg.to_string_lossy().starts_with("--profile="))
        && let Ok(p) = fs::read_to_string(home()?.join("active"))
    {
        o.profile = p
    }
    ensure!(slug(&o.profile), "Invalid profile");
    let result = match &o.cmd {
        Cmd::Login { url, device, file, session } => {
            login::login(
                &o,
                url.as_ref().or(o.server.as_ref()).context("Provide server URL")?,
                *device,
                *file,
                *session,
            )
            .await?
        }
        Cmd::Auth(Auth::List) => login::list()?,
        Cmd::Auth(Auth::Switch { profile }) => {
            ensure!(slug(profile) && login::path(profile)?.exists(), "Unknown profile");
            write_private(&home()?.join("active"), profile.as_bytes())?;
            json!(profile)
        }
        Cmd::Logout => login::logout(&o).await?,
        _ => {
            let c = login::client(&o).await?;
            if let Cmd::Unpack(u) = &o.cmd {
                o.print(u.run(&c, false).await?);
                return Ok(());
            }
            let (op, args) = match &o.cmd {
                Cmd::Whoami | Cmd::Auth(Auth::Status) => ("whoami", json!({})),
                Cmd::Projects => ("list_projects", json!({})),
                Cmd::Fileless { to, storage, meta } => {
                    let dest = c.target(to);
                    let (p, name) = dest.split_once('/').context("Specify --to project/name")?;
                    ensure!(slug(p) && slug(name), "Specify --to project/name");
                    let mut v = meta.value()?;
                    v["project"] = json!(p);
                    v["name"] = json!(name);
                    if s(&v, "title").trim().is_empty() {
                        v["title"] = json!(name);
                    }
                    v["storage"] = json!(storage);
                    ("save_fileless", v)
                }
                Cmd::Project(Project::Show { name }) => ("get_project", json!({"project":name})),
                Cmd::Project(Project::Create { name, meta } | Project::Edit { name, meta }) => {
                    let mut v = meta.value()?;
                    v["project"] = json!(name);
                    (
                        if matches!(o.cmd, Cmd::Project(Project::Create { .. })) {
                            "create_project"
                        } else {
                            "update_project"
                        },
                        v,
                    )
                }
                Cmd::Use { project } => {
                    c.api("get_project", json!({"project":project})).await?;
                    write_private(&home()?.join(format!("{}.project", o.profile)), project.as_bytes())?;
                    o.print(json!(project));
                    return Ok(());
                }
                Cmd::Ls { project, archived } => {
                    ("list_artifacts", json!({"project":project.as_ref().unwrap_or(&c.project),"archived":archived}))
                }
                Cmd::Search { query, project, tag } => ("search", json!({"query":query,"project":project,"tag":tag})),
                Cmd::Show { artifact } => (
                    if artifact.contains('@') { "get_version" } else { "get_artifact" },
                    json!({"artifact":c.target(artifact)}),
                ),
                Cmd::Versions { artifact } => ("list_versions", json!({"artifact":c.target(artifact)})),
                Cmd::Files { artifact } => ("list_files", json!({"artifact":c.target(artifact)})),
                Cmd::Cat { artifact, path } => ("read_file", json!({"artifact":c.target(artifact),"path":path})),
                Cmd::Edit { artifact, meta } => {
                    let mut v = meta.value()?;
                    v["artifact"] = json!(c.target(artifact));
                    ("update_artifact", v)
                }
                Cmd::Tag { artifact, tags } => ("add_tags", json!({"artifact":c.target(artifact),"tags":tags})),
                Cmd::Archive { artifact } | Cmd::Unarchive { artifact } => (
                    if matches!(o.cmd, Cmd::Archive { .. }) { "archive" } else { "unarchive" },
                    json!({"artifact":c.target(artifact)}),
                ),
                Cmd::Transfers => ("transfers", json!({})),
                Cmd::Cancel { id } => ("abort_upload", json!({"id":id})),
                Cmd::Approvals => ("list_approvals", json!({})),
                Cmd::Approval(Approval::Show { id }) => ("approval_status", json!({"id":id})),
                Cmd::Approve { id } | Cmd::Deny { id } => {
                    let approve = matches!(o.cmd, Cmd::Approve { .. });
                    if approve && !o.yes {
                        o.print(c.api("approval_status", json!({"id":id})).await?);
                        o.confirm("Allow this download?")?
                    }
                    (if approve { "approve" } else { "deny" }, json!({"id":id}))
                }
                Cmd::Share(Share::List) => ("shares", json!({})),
                Cmd::Share(Share::Revoke { id }) => ("revoke_share", json!({"id":id})),
                Cmd::Share(Share::Publish { artifact, id }) => {
                    let v = c.api("get_version", json!({"artifact":c.target(artifact)})).await?;
                    if !o.json {
                        o.print(v.clone());
                    }
                    o.confirm("Publish this version?")?;
                    ("publish_latest", json!({"id":id,"version":v["id"]}))
                }
                Cmd::Share(Share::Create { artifact, latest, file, expires, description }) => {
                    let expires = expires
                        .as_ref()
                        .map(|t| -> Result<i64> {
                            let (n, unit) =
                                t.split_at_checked(t.len().saturating_sub(1)).context("Invalid duration")?;
                            let n = n.parse::<i64>()?;
                            ensure!(n > 0 && n <= 36500, "Invalid duration");
                            Ok(now()
                                + n * match unit {
                                    "d" => 86400,
                                    "h" => 3600,
                                    "m" => 60,
                                    _ => bail!("Use 7d, 12h or 30m"),
                                })
                        })
                        .transpose()?;
                    o.confirm("Make these files public?")?;
                    (
                        "create_share",
                        json!({"artifact":c.target(artifact),"latest":latest,"path":file,"expires":expires,"description":description}),
                    )
                }
                _ => {
                    let out = files::execute(&o, &c, false).await?;
                    o.print(out);
                    return Ok(());
                }
            };
            c.api(op, args).await?
        }
    };
    o.print(result);
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    if let Err(e) = run().await {
        eprintln!("Error: {e:#}");
        std::process::exit(1)
    }
}
