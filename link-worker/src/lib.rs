//! Links a Discord member's verified GitHub account to the contributor role.
//! Nothing is stored: tokens live only as long as the request. Requests,
//! names and codes are never logged.

mod link;
mod page;

use link::{Callback, Connection, Contributor, GithubUser, SearchResult, Token};
use page::Page;
use serde::de::DeserializeOwned;
use worker::{Context, Env, Fetch, Headers, Method, Request, RequestInit, Response, Result, Url, event};

const USER_AGENT: &str = "DiscordBot (https://github.com/rustyardorg/rustyard, 1.0)";

struct Config {
    public_url: String,
    discord_url: String,
    github_api_url: String,
    client_id: String,
    client_secret: String,
    github_token: String,
}

impl Config {
    fn read(env: &Env) -> Option<Self> {
        let var = |name| env.var(name).ok().map(|v| v.to_string()).filter(|v| !v.is_empty());
        let secret = |name| env.secret(name).ok().map(|v| v.to_string()).filter(|v| !v.is_empty());
        Some(Self {
            public_url: var("PUBLIC_URL")?,
            discord_url: var("DISCORD_URL")?,
            github_api_url: var("GITHUB_API_URL")?,
            client_id: var("DISCORD_CLIENT_ID")?,
            client_secret: secret("DISCORD_CLIENT_SECRET")?,
            github_token: secret("GITHUB_TOKEN")?,
        })
    }

    fn discord_api(&self, path: &str) -> String {
        format!("{}/api/v10{path}", self.discord_url)
    }
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    if req.method() != Method::Get {
        return show(&Page::not_found());
    }
    let address = req.headers().get("cf-connecting-ip")?.unwrap_or_default();
    if let Ok(limiter) = env.rate_limiter("RATE_LIMITER")
        && !limiter.limit(address).await?.success
    {
        return show(&Page::busy());
    }
    let url = req.url()?;
    if !matches!(url.path(), "/" | "/callback") {
        return show(&Page::not_found());
    }
    let Some(config) = Config::read(&env) else {
        return show(&Page::not_open());
    };
    if url.path() == "/" {
        return start(&config);
    }
    let page = match link::read_callback(&url, req.headers().get("cookie")?.as_deref()) {
        Callback::Untrusted => Page::expired(),
        Callback::Cancelled => Page::cancelled(),
        Callback::Code(code) => finish(&config, &code).await.unwrap_or_else(|error| {
            worker::console_error!("linking failed: {error}");
            Page::failed()
        }),
    };
    let response = show(&page)?;
    response.headers().set("set-cookie", &link::cleared_state_cookie())?;
    Ok(response)
}

fn start(config: &Config) -> Result<Response> {
    let state = random_state()?;
    let to = link::authorize_url(&config.discord_url, &config.client_id, &config.public_url, &state)?;
    let headers = Headers::new();
    headers.set("location", to.as_str())?;
    headers.set("cache-control", "no-store")?;
    headers.set("set-cookie", &link::state_cookie(&state))?;
    Ok(Response::empty()?.with_status(302).with_headers(headers))
}

async fn finish(config: &Config, code: &str) -> Result<Page> {
    let token = exchange(config, code).await?;
    let connections: Vec<Connection> = call(
        "Discord connections",
        Method::Get,
        &config.discord_api("/users/@me/connections"),
        &token,
        None,
    )
    .await?;
    let mut best: Option<Contributor> = None;
    for id in link::github_account_ids(&connections) {
        let contributor = contributor(config, id).await?;
        if best.as_ref().is_none_or(|b| contributor.merged > b.merged) {
            best = Some(contributor);
        }
    }
    let Some(contributor) = best else {
        return Ok(Page::no_github());
    };
    let _: serde_json::Value = call(
        "Discord role connection",
        Method::Put,
        &config.discord_api(&format!("/users/@me/applications/{}/role-connection", config.client_id)),
        &token,
        Some(link::role_connection(&contributor).to_string()),
    )
    .await?;
    Ok(Page::linked(&contributor))
}

async fn exchange(config: &Config, code: &str) -> Result<String> {
    let headers = Headers::new();
    headers.set("content-type", "application/x-www-form-urlencoded")?;
    let form = link::token_form(&config.client_id, &config.client_secret, &config.public_url, code);
    let token: Token = send(
        "Discord token",
        Method::Post,
        &config.discord_api("/oauth2/token"),
        headers,
        Some(form),
    )
    .await?;
    Ok(token.access_token)
}

async fn contributor(config: &Config, id: u64) -> Result<Contributor> {
    let account = format!("{}/user/{id}", config.github_api_url);
    let GithubUser { login } = call("GitHub account", Method::Get, &account, &config.github_token, None).await?;
    let search: Url = link::merged_pull_requests_url(&config.github_api_url, &login)?;
    let SearchResult { total_count } = call(
        "GitHub search",
        Method::Get,
        search.as_str(),
        &config.github_token,
        None,
    )
    .await?;
    Ok(Contributor {
        login,
        merged: total_count,
    })
}

async fn call<T: DeserializeOwned>(
    what: &str,
    method: Method,
    url: &str,
    token: &str,
    json: Option<String>,
) -> Result<T> {
    let headers = Headers::new();
    headers.set("authorization", &format!("Bearer {token}"))?;
    if json.is_some() {
        headers.set("content-type", "application/json")?;
    }
    send(what, method, url, headers, json).await
}

async fn send<T: DeserializeOwned>(
    what: &str,
    method: Method,
    url: &str,
    headers: Headers,
    body: Option<String>,
) -> Result<T> {
    headers.set("user-agent", USER_AGENT)?;
    let mut init = RequestInit::new();
    init.with_method(method)
        .with_headers(headers)
        .with_body(body.map(Into::into));
    let mut response = Fetch::Request(Request::new_with_init(url, &init)?).send().await?;
    match response.status_code() {
        200..=299 => response.json().await,
        status => Err(format!("{what}: HTTP {status}").into()),
    }
}

fn random_state() -> Result<String> {
    use worker::js_sys::{Function, Reflect, global};
    use worker::wasm_bindgen::JsCast;
    let crypto = Reflect::get(&global(), &"crypto".into())?;
    let random_uuid: Function = Reflect::get(&crypto, &"randomUUID".into())?.dyn_into()?;
    random_uuid
        .call0(&crypto)?
        .as_string()
        .ok_or_else(|| "crypto.randomUUID gave no text".into())
}

fn show(page: &Page) -> Result<Response> {
    let response = Response::from_html(page.html())?.with_status(page.status);
    let headers = response.headers();
    headers.set("cache-control", "no-store")?;
    headers.set("referrer-policy", "no-referrer")?;
    headers.set("x-content-type-options", "nosniff")?;
    headers.set(
        "content-security-policy",
        "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    )?;
    Ok(response)
}
