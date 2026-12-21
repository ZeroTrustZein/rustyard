//! Everything here is plain Rust over `rustyard_core`: the Worker in
//! `worker/` only fetches `index.json`, reads the request and writes the
//! response. Search, records and ranking are the same code the CLI, the app
//! and the site generator use, so they cannot drift apart. Requests, queries
//! and bodies are never logged.

pub mod data;
pub mod mcp;
pub mod refresh;

pub use rustyard_core;

use percent_encoding::percent_decode_str;
use rustyard_core::api;
use rustyard_core::features::CATEGORIES;
use rustyard_core::platform::Os;
use rustyard_core::registry::{App, Index, normalize};
use rustyard_core::search;
use serde::Serialize;
use serde_json::{Value, json};
use url::Url;

pub const API: &str = "https://api.rustyard.store";
pub const SITE: &str = "https://rustyard.store";
pub const DOCS: &str = "https://rustyard.store/agents/";
pub const OPENAPI: &str = "https://rustyard.store/api/v1/openapi.json";

pub const MAX_QUERY_CHARS: usize = 200;
pub const DEFAULT_LIMIT: usize = 20;
pub const MAX_LIMIT: usize = 100;
/// Features a search can need, and as many it can leave out.
pub const MAX_FEATURES: usize = 10;
pub const MAX_COMPARE_APPS: usize = 8;
pub const MAX_COMPARE_FEATURES: usize = 30;
/// MCP request bodies. One tool call fits in a few hundred bytes.
pub const MAX_BODY: usize = 64 * 1024;
/// Requests a minute per client, enforced by the Workers rate limiter.
pub const RATE_LIMIT: u32 = 60;

const CORS: [(&str, &str); 5] = [
    ("access-control-allow-origin", "*"),
    ("access-control-allow-methods", "GET, HEAD, POST, OPTIONS"),
    (
        "access-control-allow-headers",
        "Content-Type, Accept, Authorization, Mcp-Session-Id, Mcp-Protocol-Version, Last-Event-ID",
    ),
    (
        "access-control-expose-headers",
        "Mcp-Session-Id, Mcp-Protocol-Version, Retry-After",
    ),
    ("access-control-max-age", "86400"),
];

/// Cloudflare keeps these answers in front of the Worker. Without
/// `stale-if-error=0` it would go on using them after the five minutes for
/// as long as the Worker fails.
const CACHE: &str = "public, max-age=300, stale-if-error=0";

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    /// The body of a POST; `None` when it was larger than [`MAX_BODY`].
    pub body: Option<&'a [u8]>,
    pub protocol_version: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn empty(status: u16) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    pub fn json(status: u16, value: &impl Serialize) -> Response {
        let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
        Response::empty(status)
            .header("content-type", "application/json; charset=utf-8")
            .with_body(body)
    }

    fn with_body(mut self, body: Vec<u8>) -> Response {
        self.body = body;
        self
    }

    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Response {
        self.headers.retain(|(n, _)| *n != name);
        self.headers.push((name, value.into()));
        self
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str())
    }

    pub fn value(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

pub fn error(status: u16, message: &str) -> Response {
    Response::json(status, &json!({ "error": message })).header("cache-control", "no-store")
}

pub fn too_many_requests() -> Response {
    finished(
        error(
            429,
            &format!("Too many requests: the limit is {RATE_LIMIT} a minute. Try again shortly."),
        )
        .header("retry-after", "60"),
    )
}

fn unavailable() -> Response {
    error(503, "Registry data is not available right now. Try again in a minute.").header("retry-after", "60")
}

/// The headers every response has. Cloudflare's cache keeps a response that
/// has no `cache-control`, so one that sets none is `no-store`.
fn finished(mut res: Response) -> Response {
    for (name, value) in CORS {
        res = res.header(name, value);
    }
    if res.get("cache-control").is_none() {
        res = res.header("cache-control", "no-store");
    }
    res.header("x-content-type-options", "nosniff")
}

/// Who the rate limit counts against: the IPv4 address, or the /64 of an
/// IPv6 address, since one IPv6 user usually holds a whole /64.
pub fn limit_key(ip: Option<&str>) -> String {
    let Some(ip) = ip else { return "unknown".into() };
    match ip.parse::<std::net::Ipv6Addr>() {
        Ok(v6) if v6.to_ipv4_mapped().is_none() => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
        Ok(v6) => v6.to_ipv4_mapped().map(|v4| v4.to_string()).unwrap_or_default(),
        Err(_) => ip.to_string(),
    }
}

/// `data` is `None` while there is no good registry copy.
pub fn handle(req: &Request, data: Option<&Index>) -> Response {
    if req.method == "OPTIONS" {
        return finished(Response::empty(204));
    }
    let mut res = route(req, data).unwrap_or_else(|e| e);
    if req.method == "HEAD" {
        res.body.clear();
    }
    finished(res)
}

fn route(req: &Request, data: Option<&Index>) -> Result<Response, Response> {
    let url = Url::parse(req.url).map_err(|_| error(400, "Bad request URL."))?;
    let trimmed = url.path().trim_end_matches('/');
    let path = if trimmed.is_empty() { "/" } else { trimmed };
    let data = || data.ok_or_else(unavailable);

    if path == "/mcp" {
        if req.method == "POST" {
            return Ok(mcp::handle(req.body, req.protocol_version, data().ok()));
        }
        // Stateless server: no SSE stream to open and no session to end.
        return Err(error(405, "Use POST for MCP requests.").header("allow", "POST, OPTIONS"));
    }
    if !matches!(req.method, "GET" | "HEAD") {
        return Err(error(405, "Only GET is supported here.").header("allow", "GET, HEAD, OPTIONS"));
    }

    if path == "/" {
        let about = json!({
            "name": "Rustyard registry API",
            "docs": DOCS,
            "openapi": OPENAPI,
            "mcp": format!("{API}/mcp"),
            "endpoints": [
                "/v1/search?q=",
                "/v1/apps/{id}",
                "/v1/alternatives/{program}",
                "/v1/features",
                "/v1/resolve?q=",
                "/v1/compare?apps=",
            ],
        });
        return Ok(Response::json(200, &about).header("cache-control", CACHE));
    }
    if path == "/openapi.json" {
        return Ok(Response::empty(302)
            .header("location", OPENAPI)
            .header("cache-control", CACHE));
    }

    let param = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    let bad = |e: String| error(400, &e);

    if path == "/v1/search" {
        let need = listed(&list_param(&url, "need"), "need", MAX_FEATURES).map_err(bad)?;
        let without = listed(&list_param(&url, "without"), "without", MAX_FEATURES).map_err(bad)?;
        let query = match param("q") {
            Some(q) => q,
            None if !need.is_empty() => String::new(),
            None => {
                return Err(error(
                    400,
                    "q is required unless need is given: a program to replace, an app name or keywords.",
                ));
            }
        };
        let os = parse_os(param("os").as_deref()).map_err(bad)?;
        let limit = parse_limit(param("limit").as_deref()).map_err(bad)?;
        let category = param("category");
        let filter = parse_filter(
            os,
            parse_bool(param("os_only").as_deref(), "os_only")
                .map_err(bad)?
                .unwrap_or(false),
            parse_bool(param("gui").as_deref(), "gui").map_err(bad)?,
            param("kind").as_deref(),
            param("license").as_deref(),
        )
        .map_err(bad)?;
        let include_unknown = parse_bool(param("include_unknown").as_deref(), "include_unknown")
            .map_err(bad)?
            .unwrap_or(false);
        let params = SearchParams {
            query: &query,
            os,
            category: category.as_deref(),
            filter,
            need,
            without,
            include_unknown,
            limit,
        };
        let found = search_apps(data()?, &params).map_err(bad)?;
        return Ok(Response::json(200, &found).header("cache-control", CACHE));
    }

    if path == "/v1/features" {
        let category = feature_category(param("category").as_deref()).map_err(bad)?;
        let list = list_features(data()?, category.as_deref());
        return Ok(Response::json(200, &list).header("cache-control", CACHE));
    }

    if path == "/v1/resolve" {
        let Some(text) = param("q").or_else(|| param("text")) else {
            return Err(error(400, "q is required: the words to read as features."));
        };
        let resolution = resolve_features(data()?, &text).map_err(bad)?;
        return Ok(Response::json(200, &resolution).header("cache-control", CACHE));
    }

    if path == "/v1/compare" {
        let ids = compared_ids(&list_param(&url, "apps")).map_err(bad)?;
        let features = listed(&list_param(&url, "features"), "features", MAX_COMPARE_FEATURES).map_err(bad)?;
        let index = data()?;
        let apps = apps_by_id(index, &ids).map_err(|id| {
            error(
                404,
                &format!("No application with id \"{id}\". Search with /v1/search?q=."),
            )
        })?;
        let comparison = compare_apps(index, &apps, &features).map_err(bad)?;
        return Ok(Response::json(200, &comparison).header("cache-control", CACHE));
    }

    if let Some(id) = segment(path, "/v1/apps/") {
        let index = data()?;
        return match id.and_then(|id| get_app(index, &id)) {
            Some(app) => Ok(Response::json(200, &app).header("cache-control", CACHE)),
            None => Err(error(404, "No application with this id. Search with /v1/search?q=.")),
        };
    }

    if let Some(program) = segment(path, "/v1/alternatives/") {
        let index = data()?;
        let found = match program {
            Some(p) => find_alternatives(index, &p).map_err(|e| error(400, &e))?,
            None => None,
        };
        return match found {
            Some(inc) => Ok(Response::json(200, &inc).header("cache-control", CACHE)),
            None => Err(error(
                404,
                "Rustyard does not know this program. Search with /v1/search?q=.",
            )),
        };
    }

    Err(error(404, &format!("Not found. See {DOCS}")))
}

/// Every value of a list parameter, given comma separated, repeated or both.
fn list_param(url: &Url, name: &str) -> Vec<String> {
    url.query_pairs()
        .filter(|(k, _)| k == name)
        .flat_map(|(_, v)| v.split(',').map(str::to_string).collect::<Vec<_>>())
        .collect()
}

/// The one path segment after `prefix`, percent-decoded. `Some(None)` when
/// it is not valid UTF-8; `None` when `path` is not under `prefix`.
fn segment(path: &str, prefix: &str) -> Option<Option<String>> {
    let rest = path.strip_prefix(prefix)?;
    if rest.is_empty() || rest.contains('/') {
        return None;
    }
    Some(percent_decode_str(rest).decode_utf8().ok().map(|s| s.into_owned()))
}

pub fn parse_os(os: Option<&str>) -> Result<Option<Os>, String> {
    match os {
        None | Some("") => Ok(None),
        Some(s) => serde_json::from_value(json!(s))
            .map(Some)
            .map_err(|_| "os must be one of windows, macos, linux".to_string()),
    }
}

/// The filters `search_apps` takes besides `category`. `os_only` turns `os`
/// from a ranking preference into a filter, so it needs `os`.
pub fn parse_filter(
    os: Option<Os>,
    os_only: bool,
    gui: Option<bool>,
    kind: Option<&str>,
    license: Option<&str>,
) -> Result<search::Filter, String> {
    if os_only && os.is_none() {
        return Err("os_only needs os".to_string());
    }
    Ok(search::Filter {
        os: os.filter(|_| os_only),
        gui,
        kind: parse_value(kind, "kind must be one of application, library, framework")?,
        license: parse_value(license, "license must be one of permissive, copyleft")?,
    })
}

fn parse_value<T: serde::de::DeserializeOwned>(value: Option<&str>, error: &str) -> Result<Option<T>, String> {
    match value {
        None | Some("") => Ok(None),
        Some(s) => serde_json::from_value(json!(s.to_ascii_lowercase()))
            .map(Some)
            .map_err(|_| error.to_string()),
    }
}

/// `True` too: Python's requests sends booleans that way.
pub fn parse_bool(value: Option<&str>, name: &str) -> Result<Option<bool>, String> {
    match value.map(str::to_ascii_lowercase).as_deref() {
        None | Some("") => Ok(None),
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        Some(_) => Err(format!("{name} must be true or false")),
    }
}

pub fn parse_limit(limit: Option<&str>) -> Result<usize, String> {
    match limit {
        None | Some("") => Ok(DEFAULT_LIMIT),
        Some(s) => s
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=MAX_LIMIT).contains(n) && s.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(limit_error),
    }
}

fn limit_error() -> String {
    format!("limit must be a whole number from 1 to {MAX_LIMIT}")
}

pub fn capped<'a>(value: &'a str, what: &str) -> Result<&'a str, String> {
    if value.chars().count() > MAX_QUERY_CHARS {
        return Err(format!("{what} is longer than {MAX_QUERY_CHARS} characters"));
    }
    Ok(value)
}

/// The values given for a list, trimmed and without empty ones: at most
/// `most`, each no longer than a query.
pub fn listed(values: &[impl AsRef<str>], what: &str, most: usize) -> Result<Vec<String>, String> {
    let values: Vec<String> = values
        .iter()
        .map(|v| v.as_ref().trim())
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect();
    if values.len() > most {
        return Err(format!("{what} takes at most {most} values"));
    }
    for value in &values {
        capped(value, &format!("a value in {what}"))?;
    }
    Ok(values)
}

pub struct SearchParams<'a> {
    pub query: &'a str,
    pub os: Option<Os>,
    pub category: Option<&'a str>,
    pub filter: search::Filter,
    /// Feature ids, names or aliases every app found must be known to have.
    pub need: Vec<String>,
    /// Feature ids, names or aliases no app found may be known to have.
    pub without: Vec<String>,
    pub include_unknown: bool,
    pub limit: usize,
}

pub fn search_apps(index: &Index, p: &SearchParams) -> Result<Value, String> {
    capped(p.query, "the query")?;
    let category = match p.category {
        Some(c) if !c.is_empty() => Some(capped(c, "the category")?.to_string()),
        _ => None,
    };
    let (need, without) = search::needs(index, &p.need, &p.without)?;
    let query = search::Query {
        text: p.query.to_string(),
        os: p.os,
        filter: p.filter,
        category,
        need,
        without,
        include_unknown: p.include_unknown,
    };
    let found = search::find(index, &query);
    let items: Vec<api::SearchResult> = found
        .hits
        .iter()
        .take(p.limit)
        .map(|hit| api::found_result(index, hit, &found, &query))
        .collect();
    Ok(json!({
        "schema": api::SCHEMA,
        "generated_at": index.generated_at,
        "query": p.query,
        "items": items,
        "features": api::features_asked(index, &found, &query),
    }))
}

pub fn get_app(index: &Index, id: &str) -> Option<api::AppDetail> {
    index.app(id).map(|app| api::detail(index, app))
}

pub fn find_alternatives(index: &Index, program: &str) -> Result<Option<api::IncumbentRecord>, String> {
    capped(program, "the program name")?;
    Ok(index.incumbent(program).map(|inc| api::incumbent(index, inc)))
}

pub fn list_categories(index: &Index) -> api::List<api::Category> {
    api::List::new(index, api::categories(index))
}

/// A category to list features for, as `list_features` takes it.
pub fn feature_category(category: Option<&str>) -> Result<Option<String>, String> {
    match category {
        None | Some("") => Ok(None),
        Some(c) => {
            let c = normalize(capped(c, "the category")?);
            match CATEGORIES.contains(&c.as_str()) {
                true => Ok(Some(c)),
                false => Err(format!("category must be one of {}", CATEGORIES.join(", "))),
            }
        }
    }
}

/// The same list as `features.json`, or the features that apply to apps of
/// `category`.
pub fn list_features(index: &Index, category: Option<&str>) -> api::List<api::FeatureRecord> {
    api::List::new(index, api::features_for(index, category))
}

pub fn resolve_features(index: &Index, text: &str) -> Result<api::Resolution, String> {
    Ok(api::resolve(index, capped(text, "the text")?))
}

/// The app ids to compare, each once: 2 to [`MAX_COMPARE_APPS`].
pub fn compared_ids(values: &[impl AsRef<str>]) -> Result<Vec<String>, String> {
    let mut ids = listed(values, "apps", MAX_COMPARE_APPS)?;
    let mut seen = std::collections::HashSet::new();
    ids.retain(|id| seen.insert(id.clone()));
    if ids.len() < 2 {
        return Err(format!("apps needs 2 to {MAX_COMPARE_APPS} different app ids"));
    }
    Ok(ids)
}

/// The apps with these ids, or the first id no app has.
pub fn apps_by_id<'a>(index: &'a Index, ids: &[String]) -> Result<Vec<&'a App>, String> {
    ids.iter().map(|id| index.app(id).ok_or_else(|| id.clone())).collect()
}

/// `apps` side by side on the features named, or on every feature any of
/// them has a claim for when none is named.
pub fn compare_apps(index: &Index, apps: &[&App], features: &[String]) -> Result<api::Comparison, String> {
    let features: Vec<_> = search::feature_ids(index, features)?
        .iter()
        .filter_map(|id| index.feature(id))
        .collect();
    Ok(api::compare(index, apps, &features))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rustyard_core::features::{Claim, Source, State, parse_features};
    use rustyard_core::registry::bundled;
    use std::sync::OnceLock;

    pub fn index() -> &'static Index {
        static INDEX: OnceLock<Index> = OnceLock::new();
        INDEX.get_or_init(|| Index::parse(bundled().as_bytes()).unwrap())
    }

    pub fn get(url: &str) -> Response {
        call("GET", url, None)
    }

    pub fn call(method: &str, url: &str, body: Option<&[u8]>) -> Response {
        let full = format!("https://api.rustyard.store{url}");
        handle(
            &Request {
                method,
                url: &full,
                body,
                protocol_version: None,
            },
            Some(index()),
        )
    }

    fn ids(res: &Response) -> Vec<String> {
        res.value()["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn search_finds_what_replaces_a_program_in_cli_order() {
        let res = get("/v1/search?q=grep");
        assert_eq!(res.status, 200);
        assert_eq!(res.get("cache-control"), Some(CACHE));
        let v = res.value();
        assert_eq!(v["schema"], 1);
        assert_eq!(v["query"], "grep");
        assert_eq!(v["items"][0]["id"], "ripgrep");
        assert_eq!(v["items"][0]["alternative_to"]["name"], "grep");
        let cli: Vec<String> = search::search(index(), "grep", None)
            .iter()
            .take(DEFAULT_LIMIT)
            .map(|h| h.app.id().to_string())
            .collect();
        assert_eq!(ids(&res), cli);
    }

    #[test]
    fn search_applies_limit_category_and_os() {
        assert_eq!(ids(&get("/v1/search?q=terminal&limit=2")).len(), 2);
        let terminal = get("/v1/search?q=editor&category=Terminal&limit=100").value();
        for item in terminal["items"].as_array().unwrap() {
            assert_eq!(item["category"], "terminal");
        }
        let mac: Vec<String> = search::search(index(), "editor", Some(Os::Macos))
            .iter()
            .take(5)
            .map(|h| h.app.id().to_string())
            .collect();
        assert_eq!(ids(&get("/v1/search?q=editor&os=macos&limit=5")), mac);
        assert!(ids(&get("/v1/search?q=zzzzqqqqxxxx")).is_empty());
    }

    #[test]
    fn search_filters_by_window_kind_license_and_system() {
        let items = |url: &str| get(url).value()["items"].as_array().unwrap().clone();
        for item in items("/v1/search?q=&gui=true&limit=100") {
            assert_eq!(item["gui"], true);
        }
        for item in items("/v1/search?q=&gui=false&limit=100") {
            assert_eq!(item["gui"], false);
        }
        for item in items("/v1/search?q=&kind=library&limit=100") {
            assert_eq!(item["kind"], "library");
        }
        let copyleft = items("/v1/search?q=&license=copyleft&limit=100");
        assert!(!copyleft.is_empty());
        for item in copyleft {
            let license = item["license"].as_str().unwrap();
            assert_eq!(
                search::LicenseFamily::of(license),
                Some(search::LicenseFamily::Copyleft),
                "{license}"
            );
        }
        for item in items("/v1/search?q=&os=windows&os_only=true&limit=100") {
            assert!(item["platforms"].as_array().unwrap().contains(&json!("windows")));
        }
        for fine in ["gui=True", "kind=Library", "license=PERMISSIVE", "kind="] {
            assert_eq!(get(&format!("/v1/search?q=x&{fine}")).status, 200, "{fine}");
        }
        for bad in [
            "gui=yes",
            "kind=plugin",
            "license=proprietary",
            "os_only=true",
            "os_only=1&os=linux",
        ] {
            assert_eq!(get(&format!("/v1/search?q=x&{bad}")).status, 400, "{bad}");
        }
    }

    #[test]
    fn bad_parameters_get_a_json_400() {
        for url in [
            "/v1/search",
            "/v1/search?q=x&limit=0",
            "/v1/search?q=x&limit=101",
            "/v1/search?q=x&limit=2.5",
            "/v1/search?q=x&limit=-1",
            "/v1/search?q=x&os=beos",
        ] {
            let res = get(url);
            assert_eq!(res.status, 400, "{url}");
            assert!(res.value()["error"].is_string(), "{url}");
            assert_eq!(res.get("cache-control"), Some("no-store"));
        }
        let long = "a".repeat(MAX_QUERY_CHARS + 1);
        assert_eq!(get(&format!("/v1/search?q={long}")).status, 400);
        assert_eq!(get(&format!("/v1/search?q=x&category={long}")).status, 400);
        assert_eq!(get(&format!("/v1/alternatives/{long}")).status, 400);
    }

    #[test]
    fn apps_and_alternatives() {
        let app = get("/v1/apps/ripgrep");
        assert_eq!(app.status, 200);
        let v = app.value();
        assert_eq!(v["id"], "ripgrep");
        assert!(v["files"].as_array().is_some_and(|f| !f.is_empty()));
        assert_eq!(get("/v1/apps/does-not-exist").status, 404);
        assert_eq!(get("/v1/apps/%FF").status, 404);
        assert_eq!(get("/v1/apps/a/b").status, 404);

        for name in ["grep", "GREP", "Visual%20Studio%20Code", "vscode"] {
            let res = get(&format!("/v1/alternatives/{name}"));
            assert_eq!(res.status, 200, "{name}");
            assert!(res.value()["alternatives"].as_array().is_some_and(|a| !a.is_empty()));
        }
        assert_eq!(get("/v1/alternatives/not-a-known-program").status, 404);
    }

    fn with_a_claim() -> Index {
        let mut v: Value = serde_json::from_str(&bundled()).unwrap();
        v["features"] = json!([{ "id": "gitignore", "name": "Respects .gitignore" }]);
        let ripgrep = v["apps"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|a| a["manifest"]["id"] == "ripgrep")
            .unwrap();
        ripgrep["meta"]["features"] = json!([{
            "feature": "gitignore",
            "state": "yes",
            "source": "extracted",
            "evidence": "https://github.com/BurntSushi/ripgrep/blob/master/README.md",
            "quote": "By default, ripgrep will respect gitignore rules",
        }]);
        Index::parse(&serde_json::to_vec(&v).unwrap()).unwrap()
    }

    #[test]
    fn apps_carry_their_features_and_where_each_claim_comes_from() {
        let index = with_a_claim();
        let answer = |method: &str, url: &str, body: Option<&[u8]>| {
            let full = format!("https://api.rustyard.store{url}");
            let req = Request {
                method,
                url: &full,
                body,
                protocol_version: None,
            };
            handle(&req, Some(&index)).value()
        };
        let has = json!([{ "id": "gitignore", "name": "Respects .gitignore", "state": "yes", "os": [] }]);
        let evidence = json!([{
            "id": "gitignore",
            "source": "extracted",
            "url": "https://github.com/BurntSushi/ripgrep/blob/master/README.md",
            "quote": "By default, ripgrep will respect gitignore rules",
            "checked": null,
            "note": null,
        }]);

        let app = answer("GET", "/v1/apps/ripgrep", None);
        assert_eq!(app["features"], has);
        assert_eq!(app["feature_evidence"], evidence);
        assert!(app["keywords"].is_array());

        let found = answer("GET", "/v1/search?q=ripgrep&limit=1", None);
        assert_eq!(found["items"][0]["id"], "ripgrep");
        assert_eq!(found["items"][0]["features"], has);

        let fd = answer("GET", "/v1/apps/fd", None);
        assert_eq!(
            (fd["features"].clone(), fd["feature_evidence"].clone()),
            (json!([]), json!([]))
        );

        let tool = |name: &str, args: Value| {
            let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } });
            answer("POST", "/mcp", Some(body.to_string().as_bytes()))["result"]["structuredContent"].clone()
        };
        let app = tool("get_app", json!({ "id": "ripgrep" }));
        assert_eq!(app["features"], has);
        assert_eq!(app["feature_evidence"], evidence);
        let found = tool("search_apps", json!({ "query": "ripgrep", "limit": 1 }));
        assert_eq!(found["items"][0]["features"], has);
    }

    const FEATURES: &str = r#"
[[feature]]
id = "gpu-rendering"
name = "GPU rendering"
aliases = ["gpu", "gpu accelerated"]

[[feature]]
id = "splits"
name = "Split panes"
aliases = ["panes"]
applies_to = ["terminal"]

[[feature]]
id = "vim-keybindings"
name = "Vim keybindings"
aliases = ["vi mode", "vim mode"]

[[feature]]
id = "ai-assistant"
name = "AI assistant"
aliases = ["ai"]
"#;

    fn claim(feature: &str, state: State) -> Claim {
        Claim {
            feature: feature.into(),
            state,
            source: Source::Extracted,
            evidence: "https://github.com/example/example/blob/main/README.md".into(),
            quote: Some("It does.".into()),
            checked: None,
            note: None,
            os: Vec::new(),
        }
    }

    /// The bundled index with a few features, and claims for some
    /// terminals and editors.
    pub fn with_features() -> &'static Index {
        static INDEX: OnceLock<Index> = OnceLock::new();
        INDEX.get_or_init(|| {
            let mut index = Index::parse(bundled().as_bytes()).unwrap();
            index.features = parse_features(FEATURES, &index.incumbents).unwrap();
            for (id, claims) in [
                (
                    "alacritty",
                    vec![claim("gpu-rendering", State::Yes), claim("splits", State::No)],
                ),
                (
                    "wezterm",
                    vec![claim("gpu-rendering", State::Yes), claim("splits", State::Yes)],
                ),
                (
                    "rio",
                    vec![claim("gpu-rendering", State::Yes), claim("splits", State::Partial)],
                ),
                ("zed", vec![claim("vim-keybindings", State::Yes)]),
                ("helix", vec![claim("vim-keybindings", State::Partial)]),
            ] {
                index.apps.iter_mut().find(|a| a.id() == id).unwrap().meta.features = claims;
            }
            index
        })
    }

    pub fn ask(url: &str) -> Response {
        let full = format!("https://api.rustyard.store{url}");
        let req = Request {
            method: "GET",
            url: &full,
            body: None,
            protocol_version: None,
        };
        handle(&req, Some(with_features()))
    }

    fn in_category(category: &str) -> usize {
        with_features()
            .apps
            .iter()
            .filter(|a| a.manifest.category.as_deref() == Some(category))
            .count()
    }

    #[test]
    fn search_keeps_only_apps_known_to_have_what_is_needed() {
        let gpu = ask("/v1/search?need=gpu&limit=100");
        assert_eq!(gpu.status, 200);
        let v = gpu.value();
        assert_eq!(v["query"], "");
        let mut found = ids(&gpu);
        found.sort();
        assert_eq!(found, ["alacritty", "rio", "wezterm"]);
        for item in v["items"].as_array().unwrap() {
            assert_eq!(
                item["coverage"],
                json!({ "has": ["gpu-rendering"], "partly": [], "lacks": [], "planned": [], "unknown": [] })
            );
        }
        assert_eq!(
            v["features"],
            json!({
                "read": [],
                "read_without": [],
                "need": [{ "id": "gpu-rendering", "name": "GPU rendering" }],
                "without": [],
                "include_unknown": false,
                "unknown_left_out": with_features().apps.len() - 3,
            })
        );

        for url in [
            "/v1/search?need=gpu,panes",
            "/v1/search?need=gpu&need=Split%20panes",
            "/v1/search?need=gpu-rendering,+splits+,&q=",
        ] {
            assert_eq!(ids(&ask(url)), ["wezterm", "rio"], "{url}");
        }
        let rio = ask("/v1/search?need=gpu,splits").value()["items"][1]["coverage"].clone();
        assert_eq!(
            (rio["has"].clone(), rio["partly"].clone()),
            (json!(["gpu-rendering"]), json!(["splits"]))
        );
    }

    #[test]
    fn search_can_keep_apps_no_claim_speaks_of_after_the_rest() {
        let v = ask("/v1/search?q=terminal&need=splits&include_unknown=true&limit=100").value();
        let items = v["items"].as_array().unwrap();
        let found: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
        assert_eq!(found[..2], ["wezterm", "rio"]);
        assert!(found.len() > 2 && !found.contains(&"alacritty"));
        for item in &items[2..] {
            assert_eq!(item["coverage"]["unknown"], json!(["splits"]));
        }
        assert_eq!(v["features"]["include_unknown"], true);
        assert_eq!(v["features"]["unknown_left_out"], 0);
    }

    #[test]
    fn search_leaves_out_apps_known_to_have_a_feature_but_keeps_unchecked_ones() {
        let all = ids(&ask("/v1/search?q=terminal&limit=100"));
        let without = ids(&ask("/v1/search?q=terminal&without=gpu&limit=100"));
        for id in ["alacritty", "wezterm", "rio"] {
            assert!(
                all.contains(&id.to_string()) && !without.contains(&id.to_string()),
                "{id}"
            );
        }
        assert_eq!(without.len(), all.len() - 3);
        let v = ask("/v1/search?q=terminal&without=gpu").value();
        assert_eq!(v["features"]["without"][0]["id"], "gpu-rendering");
    }

    #[test]
    fn apps_left_out_as_unknown_are_counted_only_in_the_category() {
        let v = ask("/v1/search?need=gpu&category=terminal&limit=100").value();
        let kept = v["items"].as_array().unwrap().len();
        assert_eq!(kept, 3);
        assert_eq!(v["features"]["unknown_left_out"], in_category("terminal") - kept);
        let none = ask("/v1/search?need=gpu&category=games").value();
        assert_eq!(none["features"]["unknown_left_out"], in_category("games"));
    }

    #[test]
    fn features_named_by_the_words_rank_but_leave_nothing_out() {
        let words = ask("/v1/search?q=terminal%20with%20gpu&limit=100").value();
        assert_eq!(
            words["features"]["read"],
            json!([{ "id": "gpu-rendering", "name": "GPU rendering" }])
        );
        assert_eq!(words["features"]["unknown_left_out"], 0);
        let items = words["items"].as_array().unwrap();
        assert!(
            items
                .iter()
                .any(|i| i["coverage"]["unknown"] == json!(["gpu-rendering"]))
        );
        let plain = ask("/v1/search?q=grep").value();
        assert!(plain["items"][0]["coverage"].is_null());
        assert_eq!(plain["features"]["read"], json!([]));
        assert_eq!(plain["features"]["need"], json!([]));
    }

    #[test]
    fn wrong_feature_parameters_get_a_400() {
        let typo = ask("/v1/search?need=gpu-rendring");
        assert_eq!(typo.status, 400);
        let message = typo.value()["error"].as_str().unwrap().to_string();
        assert!(message.contains("unknown feature `gpu-rendring`"), "{message}");
        assert!(message.contains("gpu-rendering"), "{message}");
        let eleven = ["gpu"; MAX_FEATURES + 1].join(",");
        let long = "a".repeat(MAX_QUERY_CHARS + 1);
        for url in [
            format!("/v1/search?need={eleven}"),
            format!("/v1/search?q=x&without={eleven}"),
            format!("/v1/search?need={long}"),
            "/v1/search?q=x&without=nothing-like-this".to_string(),
            "/v1/search?need=gpu&include_unknown=maybe".to_string(),
            "/v1/search?need=".to_string(),
            "/v1/search?need=,,".to_string(),
        ] {
            let res = ask(&url);
            assert_eq!(res.status, 400, "{url}");
            assert!(res.value()["error"].is_string(), "{url}");
        }
    }

    #[test]
    fn features_lists_the_same_as_features_json_or_one_category() {
        let all = ask("/v1/features");
        assert_eq!(all.status, 200);
        assert_eq!(all.get("cache-control"), Some(CACHE));
        let index = with_features();
        assert_eq!(all.value(), json!(api::List::new(index, api::features(index))));
        let gpu = &all.value()["items"][0];
        assert_eq!(
            (gpu["id"].clone(), gpu["apps"].clone()),
            (json!("gpu-rendering"), json!(3))
        );

        let names = |url: &str| -> Vec<String> {
            ask(url).value()["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["id"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(
            names("/v1/features?category=terminal"),
            ["gpu-rendering", "splits", "vim-keybindings", "ai-assistant"]
        );
        assert_eq!(
            names("/v1/features?category=Development"),
            ["gpu-rendering", "vim-keybindings", "ai-assistant"]
        );
        assert_eq!(names("/v1/features?category="), names("/v1/features"));
        let bad = ask("/v1/features?category=games-and-fun");
        assert_eq!(bad.status, 400);
        assert!(bad.value()["error"].as_str().unwrap().contains("terminal"));
    }

    #[test]
    fn resolve_reads_words_as_features() {
        let res = ask("/v1/resolve?q=Terminal%20with%20GPU%20and%20vi%20mode%20without%20ai");
        assert_eq!(res.status, 200);
        assert_eq!(
            res.value(),
            json!({
                "features": [
                    { "id": "gpu-rendering", "name": "GPU rendering", "words": "gpu" },
                    { "id": "vim-keybindings", "name": "Vim keybindings", "words": "vi mode" },
                ],
                "without": [{ "id": "ai-assistant", "name": "AI assistant", "words": "ai" }],
                "other_words": ["terminal"],
            })
        );
        assert_eq!(ask("/v1/resolve").status, 400);
        assert_eq!(
            ask("/v1/resolve?text=terminal%20with%20gpu").value()["features"][0]["id"],
            "gpu-rendering",
            "`text`, as resolve_features calls it, works too"
        );
        let long = "a".repeat(MAX_QUERY_CHARS + 1);
        assert_eq!(ask(&format!("/v1/resolve?q={long}")).status, 400);
    }

    #[test]
    fn compare_puts_apps_side_by_side_and_unknown_is_null() {
        let res = ask("/v1/compare?apps=alacritty,wezterm&apps=zellij&features=gpu,panes");
        assert_eq!(res.status, 200);
        let v = res.value();
        let apps: Vec<&str> = v["apps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap())
            .collect();
        assert_eq!(apps, ["alacritty", "wezterm", "zellij"]);
        assert_eq!(v["apps"][0]["page"], "https://rustyard.store/apps/alacritty/");
        let splits = &v["features"][1];
        assert_eq!(splits["id"], "splits");
        let states: Vec<Value> = splits["cells"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["state"].clone())
            .collect();
        assert_eq!(states, [json!("no"), json!("yes"), Value::Null]);
        assert!(splits["cells"][2]["evidence"].is_null());
        assert_eq!(
            splits["cells"][1]["evidence"]["url"],
            "https://github.com/example/example/blob/main/README.md"
        );

        let claimed = ask("/v1/compare?apps=zed,helix").value();
        let ids: Vec<&str> = claimed["features"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["vim-keybindings"]);

        let nine = [
            "alacritty",
            "wezterm",
            "rio",
            "zed",
            "helix",
            "zellij",
            "ripgrep",
            "fd",
            "bat",
        ]
        .join(",");
        let many = ["gpu"; MAX_COMPARE_FEATURES + 1].join(",");
        for url in [
            "/v1/compare".to_string(),
            "/v1/compare?apps=zed".to_string(),
            "/v1/compare?apps=zed,zed".to_string(),
            format!("/v1/compare?apps={nine}"),
            format!("/v1/compare?apps=zed,helix&features={many}"),
            "/v1/compare?apps=zed,helix&features=vim-keys".to_string(),
        ] {
            assert_eq!(ask(&url).status, 400, "{url}");
        }
        let unknown = ask("/v1/compare?apps=zed,no-such-app");
        assert_eq!(unknown.status, 404);
        assert!(unknown.value()["error"].as_str().unwrap().contains("no-such-app"));
    }

    #[test]
    fn http_basics() {
        let pre = call("OPTIONS", "/v1/search", None);
        assert_eq!(pre.status, 204);
        assert_eq!(pre.get("access-control-allow-origin"), Some("*"));

        let root = get("/");
        assert_eq!(root.value()["mcp"], "https://api.rustyard.store/mcp");
        assert_eq!(get("/openapi.json").get("location"), Some(OPENAPI));

        let missing = get("/nope");
        assert_eq!(missing.status, 404);
        assert!(missing.value()["error"].as_str().unwrap().contains(DOCS));
        assert_eq!(missing.get("x-content-type-options"), Some("nosniff"));

        let post = call("POST", "/v1/search?q=x", Some(b"{}"));
        assert_eq!(post.status, 405);
        assert_eq!(post.get("allow"), Some("GET, HEAD, OPTIONS"));
        assert_eq!(get("/mcp").status, 405);
        assert_eq!(call("DELETE", "/mcp", None).status, 405);

        let head = call("HEAD", "/v1/search?q=grep", None);
        assert_eq!(head.status, 200);
        assert!(head.body.is_empty());
        assert!(head.get("content-type").is_some());
    }

    #[test]
    fn only_good_reads_can_be_cached() {
        let cached = [
            "/",
            "/openapi.json",
            "/v1/search?q=grep",
            "/v1/features",
            "/v1/resolve?q=fast",
            "/v1/compare?apps=ripgrep,fd",
            "/v1/apps/ripgrep",
            "/v1/alternatives/grep",
        ];
        for url in cached {
            for method in ["GET", "HEAD"] {
                let res = call(method, url, None);
                assert!(matches!(res.status, 200 | 302), "{url}: {}", res.status);
                assert_eq!(res.get("cache-control"), Some(CACHE), "{method} {url}");
            }
        }
        let ping = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let list = br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let note = br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        for res in [
            call("POST", "/mcp", Some(ping)),
            call("POST", "/mcp", Some(list)),
            call("POST", "/mcp", Some(note)),
            call("POST", "/mcp", Some(b"[]")),
            call("POST", "/mcp", None),
            call("OPTIONS", "/v1/search?q=grep", None),
            call("POST", "/v1/search?q=grep", None),
            get("/mcp"),
            get("/nope"),
            get("/v1/search"),
            get("/v1/apps/does-not-exist"),
            get("/v1/alternatives/not-a-known-program"),
            get("/v1/compare?apps=ripgrep,does-not-exist"),
            too_many_requests(),
        ] {
            assert_eq!(res.get("cache-control"), Some("no-store"), "{res:?}");
            assert_eq!(res.get("access-control-allow-origin"), Some("*"));
        }
    }

    #[test]
    fn the_host_and_scheme_do_not_change_the_answer() {
        let about = |url| {
            let req = Request {
                method: "GET",
                url,
                body: None,
                protocol_version: None,
            };
            handle(&req, None)
        };
        assert_eq!(about("http://localhost:8787/"), about("https://api.rustyard.store/"));
    }

    #[test]
    fn no_data_is_a_503_with_retry_after() {
        let req = Request {
            method: "GET",
            url: "https://api.rustyard.store/v1/search?q=grep",
            body: None,
            protocol_version: None,
        };
        let res = handle(&req, None);
        assert_eq!(res.status, 503);
        assert_eq!(res.get("retry-after"), Some("60"));
        assert_eq!(res.get("cache-control"), Some("no-store"));
        // The root and the docs pointer need no data.
        let root = Request {
            url: "https://api.rustyard.store/",
            ..req
        };
        assert_eq!(handle(&root, None).status, 200);
    }

    #[test]
    fn rate_limit_key_is_the_ipv4_or_the_ipv6_64() {
        assert_eq!(limit_key(Some("203.0.113.9")), "203.0.113.9");
        assert_eq!(limit_key(Some("2001:db8:1:2:3:4:5:6")), "2001:db8:1:2::/64");
        assert_eq!(limit_key(Some("2001:0DB8:0001:0002::1")), "2001:db8:1:2::/64");
        assert_eq!(limit_key(Some("2001:db8::1")), "2001:db8:0:0::/64");
        assert_eq!(limit_key(Some("::ffff:203.0.113.9")), "203.0.113.9");
        assert_eq!(limit_key(None), "unknown");
        let limited = too_many_requests();
        assert_eq!(limited.status, 429);
        assert_eq!(limited.get("retry-after"), Some("60"));
        assert_eq!(limited.get("access-control-allow-origin"), Some("*"));
    }
}
