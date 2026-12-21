//! A thin shell: it keeps the registry index in memory, reads the request
//! and writes the response. What the API and the MCP server answer is
//! `rustyard_api` (`crates/api`), plain Rust over the same core the CLI uses.
//! Requests, queries and bodies are never logged.

use futures_util::StreamExt;
use futures_util::future::{Either, select};
use rustyard_api::data;
use rustyard_api::rustyard_core::registry::Index;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use worker::{
    AbortController, AbortSignal, Context, Date, Delay, Env, Fetch, Headers, Method, Request, RequestInit, Response,
    Result, event,
};

/// The registry as this isolate last saw it. Workers run one request at a
/// time per isolate thread, so a thread-local is enough.
#[derive(Default)]
struct State {
    index: Option<Rc<Index>>,
    etag: Option<String>,
    refresh: data::Refresh,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

#[event(fetch)]
async fn fetch(mut req: Request, env: Env, ctx: Context) -> Result<Response> {
    let method = req.method();
    if method != Method::Options {
        // Cloudflare sets CF-Connecting-IP at the edge; clients cannot.
        if let Ok(limiter) = env.rate_limiter("RATE_LIMITER") {
            let key = rustyard_api::limit_key(req.headers().get("cf-connecting-ip")?.as_deref());
            if !limiter.limit(key).await?.success {
                return respond(rustyard_api::too_many_requests());
            }
        }
    }

    let url = req.url()?.to_string();
    let body = if method == Method::Post {
        read_capped(&mut req).await?
    } else {
        Some(Vec::new())
    };
    let protocol = req.headers().get("mcp-protocol-version")?;
    let index = match method {
        Method::Options => None,
        _ => current(&env.var("DATA_URL")?.to_string(), &ctx).await,
    };
    let res = rustyard_api::handle(
        &rustyard_api::Request {
            method: method.as_ref(),
            url: &url,
            body: body.as_deref(),
            protocol_version: protocol.as_deref(),
        },
        index.as_deref(),
    );
    respond(res)
}

/// The request body, or `None` when it is larger than the cap (declared or
/// not), so a large body is never held in memory.
async fn read_capped(req: &mut Request) -> Result<Option<Vec<u8>>> {
    let max = rustyard_api::MAX_BODY;
    let declared = req
        .headers()
        .get("content-length")?
        .and_then(|v| v.parse::<usize>().ok());
    if declared.is_some_and(|n| n > max) {
        return Ok(None);
    }
    let mut body = Vec::new();
    let mut stream = req.stream()?;
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(&chunk?);
        if body.len() > max {
            return Ok(None);
        }
    }
    Ok(Some(body))
}

fn respond(res: rustyard_api::Response) -> Result<Response> {
    let headers = Headers::new();
    for (name, value) in &res.headers {
        headers.set(name, value)?;
    }
    let out = if res.body.is_empty() {
        Response::empty()?
    } else {
        Response::from_bytes(res.body)?
    };
    Ok(out.with_status(res.status).with_headers(headers))
}

/// The index to answer with. Waits for the first fetch; afterwards a stale
/// copy answers at once while a fresh one is fetched in the background.
async fn current(url: &str, ctx: &Context) -> Option<Rc<Index>> {
    let now = Date::now().as_millis() as f64;
    let (have, due) = STATE.with_borrow_mut(|s| {
        let due = s.refresh.start_if_due(s.index.is_some(), now);
        (s.index.clone(), due)
    });
    if due {
        let refresh = refresh(format!("{}/index.json", url.trim_end_matches('/')));
        if have.is_some() {
            ctx.wait_until(refresh);
        } else {
            refresh.await;
        }
    }
    STATE.with_borrow(|s| s.index.clone())
}

async fn refresh(url: String) {
    let (previous, etag) = STATE.with_borrow(|s| (s.index.clone(), s.etag.clone()));
    let controller = AbortController::default();
    let signal = controller.signal();
    let fetched = Box::pin(fetch_index(&url, previous.as_deref(), etag.as_deref(), &signal));
    let timeout = Delay::from(Duration::from_millis(data::FETCH_TIMEOUT_MS));
    let outcome = match select(fetched, timeout).await {
        Either::Left((outcome, _)) => outcome,
        Either::Right(_) => {
            controller.abort();
            Err("index.json timed out".into())
        }
    };
    STATE.with_borrow_mut(|s| {
        s.refresh.finished(Date::now().as_millis() as f64);
        match outcome {
            Ok(Some((index, etag))) => {
                s.index = Some(Rc::new(index));
                s.etag = etag;
            }
            // Unchanged, or never published (404 before the first copy).
            Ok(None) => {}
            // Keep the copy we have. The error only, never a request.
            Err(e) => worker::console_error!("registry refresh failed: {e}"),
        }
    });
}

type Fetched = Option<(Index, Option<String>)>;

/// A new index and its ETag, `None` when nothing changed, or why the new
/// one was not used.
async fn fetch_index(url: &str, previous: Option<&Index>, etag: Option<&str>, signal: &AbortSignal) -> Result<Fetched> {
    let headers = Headers::new();
    headers.set("accept", "application/json")?;
    if let (Some(tag), Some(_)) = (etag, previous) {
        headers.set("if-none-match", tag)?;
    }
    let mut init = RequestInit::new();
    init.with_headers(headers);
    let request = Request::new_with_init(url, &init)?;
    let mut res = Fetch::Request(request).send_with_signal(signal).await?;
    match res.status_code() {
        304 if previous.is_some() => return Ok(None),
        // A file that never existed is absent. One that disappears is more
        // likely a broken deploy or an outage: keep the copy we have.
        404 if previous.is_none() => return Ok(None),
        200 => {}
        code => return Err(format!("index.json: HTTP {code}").into()),
    }
    let declared = res
        .headers()
        .get("content-length")?
        .and_then(|v| v.parse::<usize>().ok());
    if declared.is_some_and(|n| n > data::MAX_BYTES) {
        return Err("index.json is too large".into());
    }
    let mut bytes = Vec::new();
    let mut stream = res.stream()?;
    while let Some(chunk) = stream.next().await {
        bytes.extend_from_slice(&chunk?);
        if bytes.len() > data::MAX_BYTES {
            return Err("index.json is too large".into());
        }
    }
    let new_etag = res.headers().get("etag")?;
    let index = data::accept(&bytes, previous).map_err(worker::Error::RustError)?;
    Ok(Some((index, new_etag)))
}
