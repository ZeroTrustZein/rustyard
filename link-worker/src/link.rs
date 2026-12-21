use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

pub const REPOSITORY: &str = "rustyardorg/rustyard";
const SCOPES: &str = "role_connections.write connections";
const STATE_COOKIE: &str = "__Host-state";

#[derive(Deserialize)]
pub struct Token {
    pub access_token: String,
}

#[derive(Deserialize)]
pub struct Connection {
    id: String,
    #[serde(rename = "type")]
    service: String,
    #[serde(default)]
    verified: bool,
    #[serde(default)]
    revoked: bool,
}

#[derive(Deserialize)]
pub struct GithubUser {
    pub login: String,
}

#[derive(Deserialize)]
pub struct SearchResult {
    pub total_count: u32,
}

#[derive(Debug, PartialEq)]
pub struct Contributor {
    pub login: String,
    pub merged: u32,
}

#[derive(Debug, PartialEq)]
pub enum Callback {
    Code(String),
    Cancelled,
    Untrusted,
}

pub fn redirect_uri(public_url: &str) -> String {
    format!("{public_url}/callback")
}

pub fn authorize_url(discord: &str, client_id: &str, public_url: &str, state: &str) -> Result<Url, url::ParseError> {
    Url::parse_with_params(
        &format!("{discord}/oauth2/authorize"),
        [
            ("client_id", client_id),
            ("response_type", "code"),
            ("redirect_uri", &redirect_uri(public_url)),
            ("scope", SCOPES),
            ("state", state),
        ],
    )
}

pub fn token_form(client_id: &str, client_secret: &str, public_url: &str, code: &str) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .append_pair("client_id", client_id)
        .append_pair("client_secret", client_secret)
        .append_pair("grant_type", "authorization_code")
        .append_pair("code", code)
        .append_pair("redirect_uri", &redirect_uri(public_url))
        .finish()
}

pub fn state_cookie(state: &str) -> String {
    format!("{STATE_COOKIE}={state}; Path=/; Max-Age=600; Secure; HttpOnly; SameSite=Lax")
}

pub fn cleared_state_cookie() -> String {
    format!("{STATE_COOKIE}=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Lax")
}

/// The code is only used when Discord returns the state this browser was
/// sent out with. Otherwise someone could finish their own login in another
/// person's browser.
pub fn read_callback(url: &Url, cookies: Option<&str>) -> Callback {
    let param = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let sent = cookies.and_then(state_from_cookies).filter(|state| !state.is_empty());
    if sent.is_none() || param("state").as_deref() != sent {
        return Callback::Untrusted;
    }
    param("code").map_or(Callback::Cancelled, Callback::Code)
}

fn state_from_cookies(cookies: &str) -> Option<&str> {
    cookies
        .split(';')
        .filter_map(|cookie| cookie.trim().split_once('='))
        .find(|(name, _)| *name == STATE_COOKIE)
        .map(|(_, value)| value)
}

/// GitHub's permanent account IDs. Usernames can be given up and taken by
/// someone else, so a connection without a numeric ID is not trusted.
pub fn github_account_ids(connections: &[Connection]) -> Vec<u64> {
    connections
        .iter()
        .filter(|c| c.service == "github" && c.verified && !c.revoked)
        .filter_map(|c| c.id.parse().ok())
        .collect()
}

pub fn merged_pull_requests_url(github_api: &str, login: &str) -> Result<Url, url::ParseError> {
    let query = format!("repo:{REPOSITORY} is:pr is:merged author:{login}");
    Url::parse_with_params(
        &format!("{github_api}/search/issues"),
        [("q", query.as_str()), ("per_page", "1")],
    )
}

pub fn role_connection(contributor: &Contributor) -> Value {
    json!({
        "platform_name": "GitHub",
        "platform_username": contributor.login,
        "metadata": { "merged_pull_requests": contributor.merged.to_string() },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLIC: &str = "https://link.example";

    fn callback(query: &str, cookies: Option<&str>) -> Callback {
        read_callback(&Url::parse(&format!("{PUBLIC}/callback?{query}")).unwrap(), cookies)
    }

    fn ids(connections: Value) -> Vec<u64> {
        github_account_ids(&serde_json::from_value::<Vec<Connection>>(connections).unwrap())
    }

    #[test]
    fn sends_people_to_discord_with_the_scopes_and_state() {
        let url = authorize_url("https://discord.com", "42", PUBLIC, "abc").unwrap();
        let params: Vec<_> = url.query_pairs().into_owned().collect();
        assert_eq!(url.path(), "/oauth2/authorize");
        for (key, value) in [
            ("client_id", "42"),
            ("response_type", "code"),
            ("redirect_uri", "https://link.example/callback"),
            ("scope", "role_connections.write connections"),
            ("state", "abc"),
        ] {
            assert!(params.contains(&(key.into(), value.into())), "{key}");
        }
    }

    #[test]
    fn a_code_counts_only_with_the_state_of_this_browser() {
        let ours = Some("other=1; __Host-state=abc");
        assert_eq!(callback("code=x&state=abc", ours), Callback::Code("x".into()));
        assert_eq!(callback("code=x&state=evil", ours), Callback::Untrusted);
        assert_eq!(callback("code=x", ours), Callback::Untrusted);
        assert_eq!(callback("code=x&state=abc", None), Callback::Untrusted);
        assert_eq!(callback("code=x&state=", Some("__Host-state=")), Callback::Untrusted);
        assert_eq!(callback("code=x&state=abc", Some("state=abc")), Callback::Untrusted);
    }

    #[test]
    fn saying_no_on_discord_is_a_cancel() {
        let answer = callback("error=access_denied&state=abc", Some("__Host-state=abc"));
        assert_eq!(answer, Callback::Cancelled);
    }

    #[test]
    fn only_verified_github_accounts_with_a_permanent_id_count() {
        assert_eq!(
            ids(json!([
                { "id": "1", "type": "github", "name": "a", "verified": true, "visibility": 0 },
                { "id": "2", "type": "github", "verified": false },
                { "id": "3", "type": "github", "verified": true, "revoked": true },
                { "id": "4", "type": "steam", "verified": true },
                { "id": "octocat", "type": "github", "verified": true },
                { "id": "5", "type": "github" },
            ])),
            [1]
        );
    }

    #[test]
    fn counts_merged_pull_requests_in_this_repository_only() {
        let url = merged_pull_requests_url("https://api.github.com", "octo-cat").unwrap();
        let query = url.query_pairs().find(|(k, _)| k == "q").unwrap().1.into_owned();
        assert_eq!(query, "repo:rustyardorg/rustyard is:pr is:merged author:octo-cat");
    }

    #[test]
    fn tells_discord_the_count_under_the_registered_key() {
        let registered: Value = serde_json::from_str(include_str!("../discord-metadata.json")).unwrap();
        let key = registered[0]["key"].as_str().unwrap();
        let body = role_connection(&Contributor {
            login: "octocat".into(),
            merged: 3,
        });
        assert_eq!(body["metadata"][key], "3");
        assert_eq!(body["platform_username"], "octocat");
    }

    #[test]
    fn the_token_request_escapes_what_it_carries() {
        let form = token_form("42", "s&t", PUBLIC, "a=b");
        assert!(form.contains("client_secret=s%26t") && form.contains("code=a%3Db"));
    }
}
