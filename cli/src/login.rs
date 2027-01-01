use super::*;
use axum::{Router, extract::Query, routing::get};
use std::sync::Arc;
use tokio::sync::Mutex;
const ID: &str = "cfbartifacts-cli";
pub fn origin(server: &str) -> Result<String> {
    let u = Url::parse(server)?;
    ensure!(
        (u.scheme() == "https" || local(&u)) && u.origin().ascii_serialization() == server.trim_end_matches('/'),
        "Expected an HTTPS origin"
    );
    Ok(u.origin().ascii_serialization())
}
pub fn path(name: &str) -> Result<PathBuf> {
    Ok(home()?.join(format!("{name}.json")))
}
pub fn list() -> Result<Value> {
    let mut profiles = vec![];
    if let Ok(files) = fs::read_dir(home()?) {
        for f in files.flatten() {
            let p = f.path();
            if p.extension().is_some_and(|x| x == "json") {
                profiles.push(json!({"name":p.file_stem().unwrap().to_string_lossy()}))
            }
        }
    }
    Ok(json!(profiles))
}
fn key(o: &Opt) -> Result<keyring::Entry> {
    Ok(keyring::Entry::new("cfbartifacts", &o.profile)?)
}
fn save(o: &Opt, url: &str, mut tokens: Value, file: bool) -> Result<()> {
    tokens["url"] = json!(url);
    tokens["expires"] = json!(now() + tokens["expires_in"].as_i64().unwrap_or(900) - 60);
    let mut profile = json!({"url":url,"file":file});
    if file {
        profile["tokens"] = tokens
    } else {
        key(o)?.set_password(&tokens.to_string()).context(
            "Keyring unavailable. Use login --file for restricted file storage or --session for a temporary token",
        )?
    }
    write_private(&path(&o.profile)?, &serde_json::to_vec(&profile)?)
}
fn load(o: &Opt) -> Result<(String, Value, bool)> {
    let profile: Value =
        serde_json::from_slice(&fs::read(path(&o.profile)?).context("Run cfbartifacts login <server>")?)?;
    let file = yes(&profile, "file");
    let token = if file { profile["tokens"].clone() } else { serde_json::from_str(&key(o)?.get_password()?)? };
    ensure!(token["url"] == profile["url"], "Server mismatch");
    let url = origin(s(&profile, "url"))?;
    if let Some(server) = &o.server {
        ensure!(origin(server)? == url, "Choose a profile for this server")
    }
    Ok((url, token, file))
}
pub async fn client(o: &Opt) -> Result<Client> {
    let http = http()?;
    let (url, token) = if let Ok(token) = std::env::var("CFBARTIFACTS_TOKEN") {
        (origin(o.server.as_deref().context("Provide --server with CFBARTIFACTS_TOKEN")?)?, token)
    } else {
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(home()?.join(format!("{}.lock", o.profile)))
            .context("Run cfbartifacts login <server>")?;
        lock.lock()?;
        let (url, mut token, file) = load(o)?;
        if token["expires"].as_i64().unwrap_or(0) <= now() {
            token = decode(
                http.post(format!("{url}/oauth/token"))
                    .form(&json!({"grant_type":"refresh_token","client_id":ID,"refresh_token":token["refresh_token"]}))
                    .send()
                    .await?,
            )
            .await?;
            save(o, &url, token.clone(), file)?;
        }
        (url, s(&token, "access_token").to_owned())
    };
    Ok(Client {
        url,
        token,
        http,
        project: fs::read_to_string(home()?.join(format!("{}.project", o.profile))).unwrap_or_default(),
    })
}
pub async fn logout(o: &Opt) -> Result<Value> {
    let (url, t, file) = load(o)?;
    http()?
        .post(format!("{url}/oauth/revoke"))
        .form(&json!({"token":t["refresh_token"]}))
        .send()
        .await?
        .error_for_status()?;
    if !file {
        key(o)?.delete_credential()?
    }
    fs::remove_file(path(&o.profile)?)?;
    Ok(json!("Signed out"))
}
pub async fn login(o: &Opt, u: &str, device: bool, mut file: bool, session: bool) -> Result<Value> {
    let url = origin(u)?;
    let http = http()?;
    let headless = std::env::var_os("SSH_CONNECTION").is_some()
        || cfg!(target_os = "linux")
            && std::env::var_os("DISPLAY").is_none()
            && std::env::var_os("WAYLAND_DISPLAY").is_none();
    let tokens = if device || headless {
        device_flow(&http, &url).await?
    } else {
        tokio::time::timeout(Duration::from_secs(600), browser(&http, &url)).await??
    };
    if session {
        return Ok(json!({"server":url,"CFBARTIFACTS_TOKEN":tokens["access_token"],"expires_in":tokens["expires_in"]}));
    }
    if let Err(e) = save(o, &url, tokens.clone(), file) {
        if file
            || !o.interactive()
            || !prompt("Keyring unavailable. Store credentials in a private file?", "n")?.eq_ignore_ascii_case("y")
        {
            return Err(e);
        }
        file = true;
        save(o, &url, tokens, file)?
    }
    Ok(json!({"server":url,"profile":o.profile,"storage":if file{"file"}else{"keyring"},"status":"Signed in"}))
}
async fn device_flow(http: &reqwest::Client, url: &str) -> Result<Value> {
    let device = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| std::env::consts::OS.into());
    let v = decode(
        http.post(format!("{url}/oauth/device")).form(&json!({"client_id":ID,"device_name":device})).send().await?,
    )
    .await?;
    eprintln!(
        "Open {}\nEnter code {}\nWaiting for approval (10 minutes)…",
        s(&v, "verification_uri"),
        s(&v, "user_code")
    );
    let mut interval = v["interval"].as_u64().unwrap_or(5);
    let end = now() + 600;
    while now() < end {
        tokio::time::sleep(Duration::from_secs(interval)).await;
        let result=http.post(format!("{url}/oauth/token")).form(&json!({"client_id":ID,"grant_type":"urn:ietf:params:oauth:grant-type:device_code","device_code":v["device_code"]})).send().await?;
        let reply: Value = result.json().await?;
        match s(&reply, "error") {
            "authorization_pending" => {}
            "slow_down" => interval += 5,
            "" if reply["access_token"].is_string() => return Ok(reply),
            other => bail!("Sign-in failed: {other}"),
        }
    }
    bail!("Code expired")
}
async fn browser(http: &reqwest::Client, url: &str) -> Result<Value> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let redirect = format!("http://{}/callback", listener.local_addr()?);
    let state = secret::random();
    let verifier = secret::random();
    let mut auth = Url::parse(&format!("{url}/oauth/authorize"))?;
    auth.query_pairs_mut().extend_pairs([
        ("client_id", ID),
        ("response_type", "code"),
        ("redirect_uri", &redirect),
        ("state", &state),
        ("code_challenge_method", "S256"),
        ("code_challenge", &secret::challenge(&verifier)),
    ]);
    eprintln!("Sign in at {auth}");
    let _ = webbrowser::open(auth.as_str());
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let app = Router::new().route(
        "/callback",
        get(move |Query(q): Query<Value>| async move {
            if q["state"] != state {
                return "Invalid state";
            }
            if let Some(sender) = tx.lock().await.take() {
                let _ = sender.send(s(&q, "code").to_owned());
            }
            "Return to the terminal to check sign-in."
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, app).await });
    let code = rx.await?;
    ensure!(!code.is_empty(), "Access denied");
    let result=http.post(format!("{url}/oauth/token")).form(&json!({"client_id":ID,"grant_type":"authorization_code","code":code,"code_verifier":verifier,"redirect_uri":redirect})).send().await?;
    task.abort();
    decode(result).await
}
