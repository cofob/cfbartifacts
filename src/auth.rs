use crate::*;
use axum::Form;
use openidconnect::{
    AuthenticationFlow, AuthorizationCode, ClientId, ClientSecret, CsrfToken, Nonce, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, TokenResponse,
    core::{CoreClient, CoreProviderMetadata},
};
use tower_http::cors::CorsLayer;

#[derive(Clone, Debug)]
pub struct Actor {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub policy: Value,
}
impl Actor {
    pub fn owner(&self) -> bool {
        matches!(self.kind.as_str(), "web" | "cli")
    }
    pub fn web(&self) -> bool {
        self.kind == "web"
    }
    pub fn rule(&self, p: &str) -> &Value {
        self.policy.get(p).unwrap_or(&self.policy["*"])
    }
    pub fn can(&self, p: &str, right: &str) -> bool {
        if self.owner() {
            return true;
        }
        let rule = self.rule(p);
        if right == "download" {
            return rule[right] == "allow";
        }
        yes(rule, right)
    }
    pub fn ask(&self, p: &str) -> bool {
        !self.owner() && self.rule(p)["download"] == "ask"
    }
    pub fn any(&self, right: &str) -> bool {
        self.owner()
            || self
                .policy
                .as_object()
                .is_some_and(|o| o.keys().any(|p| self.can(p, right) || right == "download" && self.ask(p)))
    }
    pub fn require(&self, p: &str, right: &str) -> Result<()> {
        ensure!(self.can(p, right), "Forbidden");
        Ok(())
    }
}
fn cookie<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|s| s.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}
fn set_cookie(c: &Config, name: &str, value: &str, age: u64) -> String {
    format!(
        "{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{}",
        if c.public_url.starts_with("https:") { "; Secure" } else { "" }
    )
}
pub fn bearer(h: &HeaderMap) -> Option<&str> {
    let (scheme, value) = h.get(header::AUTHORIZATION)?.to_str().ok()?.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then_some(value)
}
pub fn actor_for(db: &Store, id: &str) -> Result<Actor> {
    let rec = db.docs.get(&internal("connections", id)).context("Unauthorized")?;
    ensure!(
        rec["owner"] == db.owner && !yes(rec, "revoked") && rec["until"].as_i64().unwrap_or(0) > now(),
        "Unauthorized"
    );
    Ok(Actor { id: id.into(), kind: s(rec, "kind").into(), name: s(rec, "name").into(), policy: rec["policy"].clone() })
}
pub fn identify(db: &Store, h: &HeaderMap, mcp: bool) -> Result<Actor> {
    let b = bearer(h);
    let token =
        if mcp || h.contains_key(header::AUTHORIZATION) { b } else { cookie(h, "session") }.context("Unauthorized")?;
    let hash = secret::hash(token);
    let rec = db
        .docs
        .range("_cfbartifacts/connections/".to_owned()..)
        .take_while(|(k, _)| k.starts_with("_cfbartifacts/connections/"))
        .map(|(_, v)| v)
        .find(|r| r["access"] == hash && r["expires"].as_i64().unwrap_or(0) > now())
        .context("Unauthorized")?;
    let a = actor_for(db, s(rec, "id"))?;
    ensure!(
        a.kind
            == if mcp {
                "mcp"
            } else if b.is_some() {
                "cli"
            } else {
                "web"
            },
        "Unauthorized"
    );
    Ok(a)
}
type Fields = HashMap<String, String>;
pub fn routes() -> Router<App> {
    Router::new()
        .route("/.well-known/oauth-protected-resource", get(resource))
        .route("/.well-known/oauth-protected-resource/mcp", get(resource))
        .route("/.well-known/oauth-authorization-server", get(metadata))
        .route("/oauth/register", post(register))
        .route("/oauth/device", post(device))
        .route("/oauth/token", post(token))
        .route("/oauth/revoke", post(revoke))
        .layer(CorsLayer::permissive())
        .route("/auth/login", get(login))
        .route("/auth/callback", get(callback))
        .route("/oauth/authorize", get(authorize))
}
async fn resource(State(a): State<App>) -> Json<Value> {
    let u = &a.cfg.public_url;
    Json(json!({"resource":format!("{u}/mcp"),"authorization_servers":[u],"scopes_supported":["archive"]}))
}
async fn metadata(State(a): State<App>) -> Json<Value> {
    let u = &a.cfg.public_url;
    Json(
        json!({"issuer":u,"authorization_endpoint":format!("{u}/oauth/authorize"),"token_endpoint":format!("{u}/oauth/token"),"registration_endpoint":format!("{u}/oauth/register"),"revocation_endpoint":format!("{u}/oauth/revoke"),"device_authorization_endpoint":format!("{u}/oauth/device"),"response_types_supported":["code"],"grant_types_supported":["authorization_code","refresh_token","urn:ietf:params:oauth:grant-type:device_code"],"token_endpoint_auth_methods_supported":["none"],"code_challenge_methods_supported":["S256"],"scopes_supported":["archive"]}),
    )
}
async fn send(request: http::Request<Vec<u8>>) -> std::result::Result<http::Response<Vec<u8>>, std::io::Error> {
    async fn execute(r: http::Request<Vec<u8>>) -> Result<http::Response<Vec<u8>>> {
        let res = http()?.execute(reqwest::Request::try_from(r)?).await?;
        let mut b = http::Response::builder().status(res.status());
        *b.headers_mut().unwrap() = res.headers().clone();
        Ok(b.body(res.bytes().await?.to_vec())?)
    }
    execute(request).await.map_err(std::io::Error::other)
}
macro_rules! oidc {
    ($a:expr) => {{
        let c = &$a.cfg;
        let m =
            CoreProviderMetadata::discover_async(openidconnect::IssuerUrl::new(c.oidc_issuer.clone())?, &send).await?;
        CoreClient::from_provider_metadata(
            m,
            ClientId::new(c.oidc_client_id.clone()),
            Some(ClientSecret::new(c.oidc_client_secret.clone())),
        )
        .set_redirect_uri(RedirectUrl::new(format!("{}/auth/callback", c.public_url))?)
    }};
}
async fn remember(a: &App, key: String, mut v: Value) {
    let mut f = a.flows.lock().await;
    f.retain(|_, r| r["expires"].as_i64().unwrap_or_default() > now());
    v["expires"] = json!(now() + 600);
    f.insert(key, v);
}
async fn login(State(a): State<App>, Query(q): Query<Fields>) -> Response {
    async {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state, nonce) = oidc!(a)
            .authorize_url(
                AuthenticationFlow::<openidconnect::core::CoreResponseType>::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .set_pkce_challenge(challenge)
            .url();
        let back = q
            .get("return_to")
            .filter(|p| p.starts_with('/') && !p.starts_with("//") && !p.contains('\\'))
            .map(String::as_str)
            .unwrap_or("/");
        remember(
            &a,
            format!("login:{}", state.secret()),
            json!({"nonce":nonce.secret(),"verifier":verifier.secret(),"back":back}),
        )
        .await;
        Ok::<_, anyhow::Error>(
            ([(header::SET_COOKIE, set_cookie(&a.cfg, "login", state.secret(), 600))], Redirect::to(url.as_str()))
                .into_response(),
        )
    }
    .await
    .unwrap_or_else(error)
}
async fn callback(State(a): State<App>, h: HeaderMap, Query(q): Query<Fields>) -> Response {
    callback_inner(a, h, q).await.unwrap_or_else(error)
}
async fn callback_inner(a: App, h: HeaderMap, q: Fields) -> Result<Response> {
    let state = q.get("state").context("Missing state")?;
    ensure!(cookie(&h, "login") == Some(state), "Invalid login state");
    let f = a.flows.lock().await.remove(&format!("login:{state}")).context("Invalid login")?;
    ensure!(f["expires"].as_i64().unwrap_or(0) > now(), "Expired login");
    let client = oidc!(a);
    let tokens = client
        .exchange_code(AuthorizationCode::new(q.get("code").context("Missing code")?.clone()))?
        .set_pkce_verifier(PkceCodeVerifier::new(s(&f, "verifier").into()))
        .request_async(&send)
        .await?;
    let claims = tokens
        .id_token()
        .context("Missing ID token")?
        .claims(&client.id_token_verifier(), &Nonce::new(s(&f, "nonce").into()))?;
    let sub = claims.subject().as_str();
    if a.cfg.owner_sub.is_empty() {
        return Ok((StatusCode::FORBIDDEN, format!("Set CFBARTIFACTS_OWNER_SUB to {sub}")).into_response());
    }
    ensure!(sub == a.cfg.owner_sub, "Forbidden");
    let id = uid();
    let token = secret::random();
    a.db.lock().await.save(internal("connections",&id),json!({"id":id,"kind":"web","name":sub,"access":secret::hash(&token),"expires":now()+86400,"until":now()+86400})).await?;
    Ok::<_, anyhow::Error>(
        ([(header::SET_COOKIE, set_cookie(&a.cfg, "session", &token, 86400))], Redirect::to(s(&f, "back")))
            .into_response(),
    )
}
fn valid_redirect(u: &str, cli: bool) -> bool {
    Url::parse(u).is_ok_and(|r| {
        r.fragment().is_none()
            && r.username().is_empty()
            && r.password().is_none()
            && if cli {
                r.scheme() == "http"
                    && r.host_str() == Some("127.0.0.1")
                    && r.port().is_some()
                    && r.path() == "/callback"
                    && r.query().is_none()
            } else {
                r.scheme() == "https" || r.scheme() == "http" && local(&r)
            }
    })
}
async fn register(State(a): State<App>, Json(v): Json<Value>) -> Response {
    let uris = arr(&v, "redirect_uris");
    if uris.is_empty() || uris.len() > 16 || !uris.iter().all(|u| valid_redirect(u.as_str().unwrap_or(""), false)) {
        return (StatusCode::BAD_REQUEST, Json(json!({"error":"invalid_redirect_uri"}))).into_response();
    }
    let id = uid();
    let client = json!({"client_id":id,"client_name":s(&v,"client_name"),"redirect_uris":uris,"token_endpoint_auth_method":"none","grant_types":["authorization_code","refresh_token"]});
    match a.db.lock().await.save(internal("clients", &id), client.clone()).await {
        Ok(()) => (StatusCode::CREATED, Json(client)).into_response(),
        Err(e) => error(e),
    }
}
async fn authorize(State(a): State<App>, Query(q): Query<Value>) -> Response {
    authorize_inner(a, q).await.unwrap_or_else(error)
}
async fn authorize_inner(a: App, q: Value) -> Result<Response> {
    let id = s(&q, "client_id");
    let cli = id == "cfbartifacts-cli";
    let redir = s(&q, "redirect_uri");
    ensure!(
        slug(id)
            && valid_redirect(redir, cli)
            && q["response_type"] == "code"
            && q["code_challenge_method"] == "S256"
            && s(&q, "code_challenge").len() == 43,
        "Invalid authorization request"
    );
    let name = if cli {
        "cfbartifacts CLI".into()
    } else {
        let c = a.db.lock().await.get(&internal("clients", id))?;
        ensure!(arr(&c, "redirect_uris").contains(&q["redirect_uri"]), "Invalid redirect URI");
        ensure!(
            s(&q, "resource").is_empty() || q["resource"] == format!("{}/mcp", a.cfg.public_url),
            "Invalid resource"
        );
        s(&c, "client_name").to_string()
    };
    let token = uid();
    remember(&a,format!("consent:{token}"),json!({"client":id,"name":name,"kind":if cli{"cli"}else{"mcp"},"redirect":redir,"challenge":q["code_challenge"],"state":q["state"]})).await;
    Ok::<_, anyhow::Error>(Redirect::to(&format!("/connect?request={token}")).into_response())
}
async fn device(State(a): State<App>, Form(q): Form<Value>) -> Response {
    if q["client_id"] != "cfbartifacts-cli" {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let raw = uid()[..8].to_ascii_uppercase();
    let code = format!("{}-{}", &raw[..4], &raw[4..]);
    let token = secret::random();
    remember(&a,format!("device:{}",secret::hash(&token)),json!({"kind":"cli","client":"cfbartifacts-cli","name":s(&q,"device_name"),"user_code":code,"poll":0,"interval":5})).await;
    Json(json!({"device_code":token,"user_code":code,"verification_uri":format!("{}/device",a.cfg.public_url),"expires_in":600,"interval":5})).into_response()
}
pub async fn consent(a: &App, op: &str, v: &Value) -> Result<Value> {
    let mut flows = a.flows.lock().await;
    let code = s(v, "code").to_ascii_uppercase();
    let key = if !code.is_empty() {
        let limit = flows.entry("attempts".into()).or_insert(json!({"expires":now()+60,"count":0}));
        if limit["expires"].as_i64().unwrap_or(0) <= now() {
            *limit = json!({"expires":now()+60,"count":0})
        }
        let n = limit["count"].as_i64().unwrap_or_default() + 1;
        ensure!(n <= 30, "Too many attempts");
        limit["count"] = json!(n);
        flows.iter().find(|(_, r)| r["user_code"] == code).map(|(k, _)| k.clone()).context("Invalid code")?
    } else {
        format!("consent:{}", s(v, "request"))
    };
    let f = flows.get_mut(&key).context("Expired request")?;
    ensure!(f["expires"].as_i64().unwrap_or(0) > now() && f["decision"].is_null(), "Expired request");
    if op == "consent" {
        return Ok(json!({"kind":f["kind"],"name":f["name"],"redirect":f["redirect"],"code":code}));
    }
    f["decision"] = json!(if yes(v, "allow") { "allow" } else { "deny" });
    f["policy"] = v["policy"].clone();
    if !code.is_empty() {
        return Ok(json!({"done":true}));
    }
    let f = flows.remove(&key).unwrap();
    let mut url = Url::parse(s(&f, "redirect"))?;
    if let Some(state) = f["state"].as_str() {
        url.query_pairs_mut().append_pair("state", state);
    }
    url.query_pairs_mut().append_pair("iss", &a.cfg.public_url);
    if yes(v, "allow") {
        let code = secret::random();
        url.query_pairs_mut().append_pair("code", &code);
        flows.insert(format!("code:{}", secret::hash(&code)), f);
    } else {
        url.query_pairs_mut().append_pair("error", "access_denied");
    }
    Ok(json!({"redirect":url.to_string()}))
}
async fn token(State(a): State<App>, Form(q): Form<Value>) -> Response {
    match exchange(&a, q).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => {
            let msg = e.to_string();
            let err = match msg.as_str() {
                "expired_token" | "authorization_pending" | "slow_down" | "access_denied" => msg.as_str(),
                _ => "invalid_grant",
            };
            (StatusCode::BAD_REQUEST, Json(json!({"error":err}))).into_response()
        }
    }
}
async fn exchange(a: &App, q: Value) -> Result<Value> {
    let mut db = a.db.lock().await;
    let mut grant = if q["grant_type"] == "refresh_token" {
        let digest = secret::hash(s(&q, "refresh_token"));
        let mut g = db
            .group("connections")
            .into_iter()
            .find(|g| {
                g["client"] == q["client_id"] && (g["refresh"] == digest || arr(g, "old").iter().any(|x| x == &digest))
            })
            .context("Unknown token")?;
        actor_for(&db, s(&g, "id"))?;
        if g["refresh"] != digest {
            g["revoked"] = json!(true);
            db.save(internal("connections", s(&g, "id")), g).await?;
            bail!("Reuse")
        }
        g["old"].as_array_mut().unwrap().push(json!(digest));
        g
    } else {
        let device = q["grant_type"] == "urn:ietf:params:oauth:grant-type:device_code";
        ensure!(device || q["grant_type"] == "authorization_code", "Bad grant");
        let key = if device {
            format!("device:{}", secret::hash(s(&q, "device_code")))
        } else {
            format!("code:{}", secret::hash(s(&q, "code")))
        };
        let mut flows = a.flows.lock().await;
        let f = flows.get_mut(&key).context("expired_token")?;
        ensure!(f["expires"].as_i64().unwrap_or(0) > now() && f["client"] == q["client_id"], "expired_token");
        if device {
            if f["decision"].is_null() {
                let interval = f["interval"].as_i64().unwrap_or(5);
                if now() < f["poll"].as_i64().unwrap_or_default() + interval {
                    f["interval"] = json!(interval + 5);
                    bail!("slow_down")
                }
                f["poll"] = json!(now());
                bail!("authorization_pending")
            }
        } else {
            ensure!(
                f["challenge"] == secret::challenge(s(&q, "code_verifier")) && q["redirect_uri"] == f["redirect"],
                "Invalid verifier"
            )
        }
        let f = flows.remove(&key).unwrap();
        ensure!(f["decision"] == "allow", "access_denied");
        json!({"id":uid(),"created":timestamp(),"kind":f["kind"],"client":f["client"],"name":f["name"],"policy":f["policy"],"old":[]})
    };
    let access = secret::random();
    let refresh = secret::random();
    grant["access"] = json!(secret::hash(&access));
    grant["refresh"] = json!(secret::hash(&refresh));
    grant["expires"] = json!(now() + 900);
    grant["until"] = json!(now() + 90 * 86400);
    db.save(internal("connections", s(&grant, "id")), grant).await?;
    Ok(json!({"access_token":access,"refresh_token":refresh,"token_type":"Bearer","expires_in":900,"scope":"archive"}))
}
async fn revoke(State(a): State<App>, Form(q): Form<Value>) -> Response {
    let digest = secret::hash(s(&q, "token"));
    let mut db = a.db.lock().await;
    if let Some(mut g) = db.group("connections").into_iter().find(|g| g["refresh"] == digest || g["access"] == digest) {
        g["revoked"] = json!(true);
        if let Err(e) = db.save(internal("connections", s(&g, "id")), g).await {
            return error(e);
        }
    }
    StatusCode::OK.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_overrides_do_not_merge() {
        let actor = Actor {
            id: "g".into(),
            kind: "mcp".into(),
            name: "connector".into(),
            policy: json!({"*":{"catalog":true,"download":"allow"},"restricted":{"upload":true,"download":"ask"}}),
        };
        assert!(actor.can("dev", "download"));
        assert!(!actor.can("restricted", "catalog"));
        assert!(!actor.can("restricted", "download"));
        assert!(actor.ask("restricted"));
        assert!(!actor.web() && !actor.owner());
    }
    #[test]
    fn loopback_only() {
        assert!(valid_redirect("http://127.0.0.1:8080/callback", true));
        for url in
            ["https://example.com/callback", "http://localhost:9000/callback", "http://127.0.0.1:1234/callback?next=1"]
        {
            assert!(!valid_redirect(url, true));
        }
    }
}
