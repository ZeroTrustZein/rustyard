//! A thin shell: it keeps the registry index in memory, reads the request
//! and writes the response. What the API and the MCP server answer is
//! `rustyard_api` (`crates/api`), plain Rust over the same core the CLI uses.
//! Requests, queries and bodies are never logged.

use futures_util::StreamExt;
use futures_util::future::{Either, select};
use rustyard_api::data;
use rustyard_api::refresh::{Outcome, Registry, Step, TIMEOUT_MS, Ticket};
use rustyard_api::rustyard_core::registry::Index;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use worker::{
    AbortController, AbortSignal, Context, Date, Delay, Env, Fetch, Headers, Method, Request, RequestInit, Response,
    Result, event,
};

// Workers run one request at a time per isolate thread, so a thread-local is
// enough.
thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::default();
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

/// The index to answer with. Waits for a fetch only when there is no copy;
/// a stale one answers at once while a fresh one is fetched in the
/// background.
async fn current(url: &str, ctx: &Context) -> Option<Rc<Index>> {
    let url = format!("{}/index.json", url.trim_end_matches('/'));
    match REGISTRY.with_borrow_mut(|registry| registry.next_step(now_ms())) {
        Step::Answer => {}
        Step::RefreshBehind(ticket) => ctx.wait_until(refresh(url, ticket)),
        Step::FetchFirst(ticket) => refresh(url, ticket).await,
    }
    REGISTRY.with_borrow(Registry::index)
}

/// Workers stop this clock between I/O, so it is the time of the last I/O.
fn now_ms() -> u64 {
    Date::now().as_millis()
}

async fn refresh(url: String, ticket: Ticket) {
    let outcome = fetch_in_time(&url, &ticket).await;
    if let Err(e) = REGISTRY.with_borrow_mut(|registry| registry.finish(&ticket, now_ms(), outcome)) {
        // The error only, never a request.
        worker::console_error!("registry refresh failed: {e}");
    }
}

async fn fetch_in_time(url: &str, ticket: &Ticket) -> Outcome {
    let controller = AbortController::default();
    let signal = controller.signal();
    let fetched = Box::pin(fetch_index(url, ticket, &signal));
    let outcome = match select(fetched, Delay::from(Duration::from_millis(TIMEOUT_MS))).await {
        Either::Left((Ok(outcome), _)) => outcome,
        Either::Left((Err(e), _)) => Outcome::Failed(e.to_string()),
        Either::Right(_) => Outcome::Failed("index.json timed out".into()),
    };
    // Also closes a body that was not read to the end.
    controller.abort();
    outcome
}

async fn fetch_index(url: &str, ticket: &Ticket, signal: &AbortSignal) -> Result<Outcome> {
    let headers = Headers::new();
    headers.set("accept", "application/json")?;
    if let Some(etag) = &ticket.etag {
        headers.set("if-none-match", etag)?;
    }
    let mut init = RequestInit::new();
    init.with_headers(headers);
    let request = Request::new_with_init(url, &init)?;
    let mut res = Fetch::Request(request).send_with_signal(signal).await?;
    match res.status_code() {
        200 => {}
        304 if ticket.etag.is_some() => return Ok(Outcome::Unchanged),
        404 => return Ok(Outcome::Missing),
        code => return Err(format!("index.json: HTTP {code}").into()),
    }
    let etag = res.headers().get("etag")?;
    if REGISTRY.with_borrow(|registry| registry.holds(etag.as_deref())) {
        return Ok(Outcome::Unchanged);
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
    Ok(Outcome::New { bytes, etag })
}
