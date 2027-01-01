use crate::*;
use clap::{Parser, Subcommand};
use std::{fs, io::Write, path::PathBuf};

#[derive(Parser)]
#[command(version, about = "cfbartifacts server and storage administration")]
struct Opt {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}
#[derive(Subcommand)]
enum Cmd {
    /// Start the HTTP server
    Serve,
    /// Write an example server configuration
    Setup,
    /// Test S3 and OIDC configuration
    Check,
    /// Refresh the local catalog from S3
    Sync,
    /// Rebuild the search index from object manifests
    Reindex,
    /// Verify all objects using the server configuration
    Verify,
}

pub async fn run() -> Result<()> {
    let o = Opt::parse();
    match o.cmd {
        Cmd::Serve => serve(Config::load()?).await,
        Cmd::Setup => {
            let path = PathBuf::from(std::env::var("CFBARTIFACTS_CONFIG").unwrap_or("config.toml".into()));
            let mut opts = fs::OpenOptions::new();
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
            let mut file = opts.write(true).create_new(true).open(&path)?;
            file.write_all(include_bytes!("../config.example.toml"))?;
            println!("Edit {}", path.display());
            Ok(())
        }
        Cmd::Sync | Cmd::Reindex | Cmd::Check | Cmd::Verify => {
            let c = Config::load()?;
            let db = Store::load(&c).await?;
            if matches!(o.cmd, Cmd::Check) {
                http()?
                    .get(format!("{}/.well-known/openid-configuration", c.oidc_issuer.trim_end_matches('/')))
                    .send()
                    .await?
                    .error_for_status()?;
            }
            if matches!(o.cmd, Cmd::Verify) {
                for v in db.docs.values().filter(|v| v["kind"] == "version") {
                    for f in arr(v, "files") {
                        ensure!(db.bucket.digest(s(f, "key")).await? == s(f, "sha256"), "Mismatch: {}", s(f, "key"));
                    }
                }
            }
            if o.json {
                println!("{}", json!({"ok":true,"records":db.docs.len()}));
            } else {
                println!("OK · {} records", db.docs.len());
            }
            Ok(())
        }
    }
}
