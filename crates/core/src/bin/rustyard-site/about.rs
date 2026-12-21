//! The pages about Rustyard: why, about, agents and code signing.

use crate::alternatives::replaced_programs;
use crate::layout::{breadcrumbs, command, features, json_ld, layout, pixel};
use crate::people::{Contributor, Faces, avatar};
use crate::rustyard::{API, GLAMA_CONNECTOR, REPLACES, REPO, SITE, TO_REPO, rustyard_version};
use crate::static_files::{BADGE, asset};
use crate::text::{esc, listed};
use rustyard_core::credits::{self, PEOPLE, Person};
use rustyard_core::registry::Index;
use serde_json::{Value, json};
use std::fmt::Write;

pub(super) fn agents_page(index: &Index) -> String {
    let body = format!(
        r#"<header class="page-head"><h1>Use Rustyard from AI agents</h1>
<p class="intro">Claude, Codex, Cursor and other agents can search the {n} applications here, find what replaces a program, and install apps on your computer through Rustyard.</p></header>
<div class="doc">
<h2 id="mcp">{px_native}On your computer: <code>rustyard mcp</code></h2>
<p>An MCP server that comes with Rustyard. Agents can search, read details, list what Rustyard installed, scan for programs with a Rust alternative, and install, update or uninstall apps. Each change needs your approval. It refuses downloads it cannot verify, installers that need administrator rights and package managers other than Homebrew, and tells you the command to run yourself instead.</p>
{add_local}
<p>Codex, in <code>~/.codex/config.toml</code>:</p>
<pre><code>[mcp_servers.rustyard]
command = "rustyard"
args = ["mcp"]</code></pre>
<p>Other agents: run the command <code>rustyard mcp</code> as a stdio MCP server. <a href="/get/">Get Rustyard</a> first.</p>
<h2>{px_agents}On the web: {api}/mcp</h2>
<p>A read-only MCP server for agents that cannot run programs, such as claude.ai and ChatGPT. It searches the registry and returns details and alternatives. It installs nothing.</p>
{add_web}
<p>Glama lists it with its tools and a quality score, and lets you try it in the browser: <a href="{GLAMA_CONNECTOR}">Rustyard on Glama</a>.</p>
<h2 id="api">{px_search}Search API</h2>
<pre><code>GET {api}/v1/search?q=postman
GET {api}/v1/alternatives/vscode
GET {api}/v1/apps/ripgrep</code></pre>
<p>Search ranks results the way Rustyard does: searching for a program you use finds what replaces it, and with several words, apps that match more of them come first. <code>os</code> (<code>windows</code>, <code>macos</code>, <code>linux</code>) ranks apps for that system first. <code>category</code>, <code>os_only=true</code>, <code>gui</code> (<code>true</code> or <code>false</code>), <code>kind</code> (<code>application</code>, <code>library</code>, <code>framework</code>) and <code>license</code> (<code>permissive</code>, <code>copyleft</code>) narrow the results; <code>limit</code> caps them. Queries are not logged.</p>
<h2>{px_list}Data files</h2>
<p>The whole registry as JSON, rebuilt after every change. No key, no limit, any origin.</p>
<ul>
<li><a href="{SITE}/api/v1/apps.json">/api/v1/apps.json</a>: every application</li>
<li><code>/api/v1/apps/&lt;id&gt;.json</code>: one application with its release files and SHA-256 digests</li>
<li><a href="{SITE}/api/v1/incumbents.json">/api/v1/incumbents.json</a>: programs Rustyard knows a replacement for</li>
<li><a href="{SITE}/api/v1/categories.json">/api/v1/categories.json</a></li>
<li><a href="{SITE}/api/v1/features.json">/api/v1/features.json</a>: features apps can have, with how many apps are known to have each</li>
<li><a href="{SITE}/api/v1/index.json">/api/v1/index.json</a>: the registry index Rustyard itself reads</li>
<li><a href="{SITE}/api/v1/openapi.json">/api/v1/openapi.json</a>: OpenAPI description of all of the above</li>
</ul>
<p>Records carry <code>"schema": 1</code>. Within a schema version fields are only added, never renamed or removed. In a terminal, <code>rustyard search</code>, <code>info</code> and <code>list</code> print the same records with <code>--json</code>.</p>
<h2 id="build">Build on Rustyard</h2>
<p>The search API, the MCP servers and the data files are not only for agents. Some things they make possible:</p>
{ideas}
<p>Built something? <a {TO_REPO} href="{REPO}/discussions/categories/show-and-tell">Share it in Show and tell</a> and we will link to it.</p>
<h2 id="badge">{px_plus}For app makers</h2>
<p>Every app's page here has a <strong>Listed on Rustyard</strong> badge to copy into its README, linking to that page:</p>
<p><img src="{badge}" width="116" height="20" alt="Listed on Rustyard"></p>
<pre><code>[![Listed on Rustyard]({SITE}/{BADGE})]({SITE}/apps/&lt;id&gt;/)</code></pre>
<p>Not listed yet? Adding an app takes a four-line file and a pull request: <a {TO_REPO} href="{REPO}/blob/main/CONTRIBUTING.md#add-an-app">Add an app</a>.</p>
</div>
"#,
        n = index.apps.len(),
        api = API,
        add_local = command("claude mcp add rustyard -- rustyard mcp", ""),
        add_web = command(&format!("claude mcp add --transport http rustyard-web {API}/mcp"), ""),
        badge = asset(BADGE),
        px_native = pixel("native"),
        px_agents = pixel("agents"),
        px_search = pixel("search"),
        px_list = pixel("list"),
        px_plus = pixel("plus"),
        ideas = features(&[
            (
                "puzzle",
                "A browser extension",
                "that suggests a Rust alternative on the website of the program you are looking at."
            ),
            (
                "compare",
                "A comparison page",
                "for the Rust apps that do one job, kept current from <code>apps.json</code>."
            ),
            (
                "agents",
                "An agent",
                "that notices an old tool in a project, finds what replaces it and offers to install it with <code>rustyard mcp</code>."
            ),
            (
                "distro",
                "A Linux distribution or launcher",
                "that offers Rust software from the same catalog."
            ),
        ]),
    );
    layout(
        "Rustyard MCP server and API: Rust apps for AI agents",
        "Connect Claude, ChatGPT, Codex or Cursor to Rustyard’s registry of Rust apps: a local and a remote MCP server, a REST API and open JSON data. No key needed.",
        "agents/",
        &body,
    )
}

/// A person as schema.org sees them, with an id the other pages point to.
pub(super) fn person_ld(p: &Person) -> Value {
    let mut same: Vec<&str> = p.linkedin.into_iter().collect();
    same.push(p.github);
    json!({
        "@type": "Person",
        "@id": person_id(p),
        "name": p.name,
        "url": p.linkedin.unwrap_or(p.github),
        "sameAs": same,
        "jobTitle": credits::ROLE,
        "worksFor": { "@type": "Organization", "name": credits::EMPLOYER.0, "url": credits::EMPLOYER.1 },
        "memberOf": { "@id": format!("{SITE}/#organization") },
    })
}

fn person_id(p: &Person) -> String {
    format!("{SITE}/about/#{}", p.login.to_lowercase())
}

pub(super) fn rustyard_ld(version: &str) -> Vec<Value> {
    let people: Vec<Value> = PEOPLE.iter().map(|p| json!({ "@id": person_id(p) })).collect();
    vec![
        json!({
            "@type": "Organization",
            "@id": format!("{SITE}/#organization"),
            "name": "Rustyard",
            "url": format!("{SITE}/"),
            "logo": format!("{SITE}/logo.png"),
            "sameAs": [REPO],
            "member": people,
        }),
        json!({
            "@type": "SoftwareApplication",
            "@id": format!("{SITE}/#app"),
            "name": "Rustyard",
            "description": format!("A free, open-source app store and package manager for applications written in Rust, and an alternative to the {REPLACES}. It finds Rust alternatives to programs you use and installs them on Windows, macOS and Linux, with an MCP server and a public API for AI agents."),
            "softwareVersion": version,
            "downloadUrl": format!("{SITE}/get/"),
            "releaseNotes": format!("{REPO}/releases/latest"),
            "url": format!("{SITE}/"),
            "applicationCategory": "UtilitiesApplication",
            "operatingSystem": "Windows 10, Windows 11, macOS 11 or later, Linux",
            "license": "https://opensource.org/licenses/MIT",
            "codeRepository": REPO,
            "offers": { "@type": "Offer", "price": "0", "priceCurrency": "USD" },
            "author": people,
            "publisher": { "@id": format!("{SITE}/#organization") },
        }),
    ]
}

/// Where the site's borrowed artwork and fonts come from, as their licences ask.
const ARTWORK: &str = r#"<section class="block doc"><h2>Artwork and fonts</h2>
<p>The R in the front page’s headline is the Rust logo © Rust Foundation, <a href="https://creativecommons.org/licenses/by/4.0/">CC-BY 4.0</a>, from <a href="https://github.com/rust-lang/rust-artwork">rust-lang/rust-artwork</a>, recoloured. Rustyard is not affiliated with or endorsed by the Rust Foundation.</p>
<p>The site is set in Geist and Geist Mono by Vercel, under the SIL Open Font License, which is served beside the fonts.</p></section>
"#;

pub(super) fn why_page(index: &Index) -> String {
    let mut body = format!(
        r#"<header class="page-head"><h1>Why we built Rustyard</h1>
<p class="intro">Three of us started Rustyard on Dec 14, 2026. This is why.</p></header>
<div class="doc">
<h2>{px_bubble}The question we kept asking</h2>
<p>A lot of good software is written in Rust now: Zed, RustDesk, ripgrep, uv, Typst, Helix. You find it if you already know the name. We kept coming at it from the other end: I use VS Code, or grep, or TeamViewer. Is there something written in Rust that does that job, and how close does it get?</p>
<p>Each of these projects also ships in its own way: an archive on GitHub, a Homebrew formula, a WinGet package, <code>cargo install</code>. Use several of them and you install each one a different way, then update each one the way you installed it.</p>
<p>Rustyard answers the question, then installs what you pick, the same way on Windows, macOS and Linux.</p>
<h2>{px_search}Search by what you already use</h2>
<p>Type the name of a program you use. Rustyard lists the Rust apps that can replace it and says how well. A drop-in does the same job in the same way, so what you know carries over. A similar one covers much of the same but works its own way, and the listing says what is missing. Zed is like VS Code rather than a drop-in for it, for example, because many VS Code extensions have no Zed version yet, and its listing says so before you download anything.</p>
<p>The catalog has {n} apps and knows a replacement for {m} programs. <a href="/alternatives/">See them by program</a>.</p>
<h2>{px_verified}Where a download comes from</h2>
<p>Before you approve an install, Rustyard tells you how the file will be checked: against a checksum the project published, a SHA-256 pinned in the registry, or the digest GitHub recorded at upload. If the file does not match, it is deleted and nothing is installed. If no checksum exists, you are told before you approve.</p>
<p>A match shows that you got the file the project released. It does not show that the software is safe, and being written in Rust does not make it safe either. So projects that few people use yet are labelled New project, and before you install one, Rustyard shows how old it is, its stars, who publishes it and a link to the file on VirusTotal.</p>
<p>Each app is a few lines of TOML in the repository. A manifest is data: there is no field for scripts or commands. Anyone can add an app with a pull request. CI checks the release files, the publisher and the dependencies, Claude reads the source, and the Linux programs are run once in a sandbox. When every check passes, the app is listed. When a check cannot decide, or a listed app changes, a maintainer looks. <a {TO_REPO} href="{REPO}/blob/main/docs/HOW-IT-WORKS.md#security">How the checks work</a>.</p>
<h2>{px_oxidize}Replacing a tool, and undoing it</h2>
<p><code>rustyard oxidize</code> looks at the programs on your computer and lists the ones that have a Rust alternative. <code>rustyard replace ripgrep</code> installs ripgrep and makes the <code>grep</code> command run ripgrep in new terminals, through one marked line in your shell profile. That line loads only in interactive shells, so scripts keep the real grep. <code>rustyard restore ripgrep</code> takes the line out again. The original program is never touched.</p>
<h2>{px_list}What it does not do yet</h2>
<ul>
<li>Signature files are detected but not verified. Only checksums are.</li>
<li>The Windows build is not code-signed yet, so SmartScreen may warn you the first time you open it.</li>
<li>It lists only software written in Rust. If the best open-source replacement for a program is written in Go or C, you will not find it here. We keep the catalog to Rust to keep it focused, not because the Rust version is always better.</li>
</ul>
<h2>{px_tools}How we build it</h2>
<p>Rustyard is one native program: the desktop app and the command line together, with no account and no telemetry. We build it with a lot of help from Claude Code. Every code change runs tests that install, update and remove real apps on Windows, Intel Macs and Linux.</p>
<p>Anyone can read the catalog without a key, including scripts and AI agents, through a REST API, JSON files or two MCP servers. <a href="/agents/">Rustyard for agents</a>.</p>
<h2>{px_plus}Help us get it right</h2>
<p><a {TO_REPO} href="{REPO}/issues/new/choose">Open an issue</a> if you cannot find a Rust alternative for a program you use, or if a drop-in or similar label is wrong. To list an app, see <a {TO_REPO} href="{REPO}/blob/main/CONTRIBUTING.md#add-an-app">Add an app</a>. If you build something on the catalog, <a {TO_REPO} href="{REPO}/discussions/categories/show-and-tell">share it in Show and tell</a>. For questions or a chat, <a href="/discord/">join our Discord</a>.</p>
<p><a class="button" href="/get/">Get Rustyard</a></p>
</div>
"#,
        n = index.apps.len(),
        m = replaced_programs(index),
        px_bubble = pixel("bubble"),
        px_search = pixel("search"),
        px_verified = pixel("verified"),
        px_oxidize = pixel("oxidize"),
        px_list = pixel("list"),
        px_tools = pixel("tools"),
        px_plus = pixel("plus"),
    );
    let graph = vec![
        json!({
            "@type": "Article",
            "headline": "Why we built Rustyard",
            "url": format!("{SITE}/why/"),
            "datePublished": "2026-12-19",
            "author": { "@id": format!("{SITE}/#organization") },
            "about": { "@id": format!("{SITE}/#app") },
        }),
        breadcrumbs(&[("Rustyard", ""), ("Why we built it", "why/")]),
    ];
    body.push_str(&json_ld(graph));
    layout(
        "Why we built Rustyard, the app store for Rust software",
        "Why three people built Rustyard: search by the program you already use, honest drop-in and similar labels, checked downloads, and what it does not do yet.",
        "why/",
        &body,
    )
}

/// Where signing with SignPath stands. Once they have accepted Rustyard and
/// the Windows files are signed, replace all of it with `<p>` and SignPath's
/// sentence alone; the rest of the page stays true.
const SIGNING_STATUS: &str = r#"<p><strong>The Windows files are not code-signed yet</strong>, so Windows may show a warning the first time you open one. We have applied to <a href="https://signpath.org">SignPath Foundation</a>, which signs open-source software for free. They have not accepted us yet.</p>
<p>Once they accept us and signing starts, this will apply to the Windows files: “Free code signing provided by <a href="https://about.signpath.io">SignPath.io</a>, certificate by <a href="https://signpath.org">SignPath Foundation</a>”.</p>"#;

/// The policy SignPath Foundation asks a project to publish before it applies.
pub(super) fn signing_page() -> String {
    let people: Vec<String> = PEOPLE
        .iter()
        .map(|p| format!(r#"{} (<a href="{}">{}</a>)"#, esc(p.name), esc(p.github), esc(p.login)))
        .collect();
    let mut body = format!(
        r#"<header class="page-head"><h1>Code signing policy</h1>
<p class="intro">Who signs Rustyard’s files, who has to approve it, and what Rustyard sends over the network.</p></header>
<div class="doc">
<h2>Windows</h2>
{SIGNING_STATUS}
<h2>macOS and Linux</h2>
<p>The macOS app is signed with an Apple Developer ID certificate and notarized by Apple. The Linux .deb and .rpm are not signed with a package key.</p>
<h2>Who does what</h2>
<p>The same three people, the owners of the <a href="https://github.com/rustyardorg">rustyardorg</a> organization on GitHub, have all three roles: {people}.</p>
<ul>
<li><strong>Committers</strong> can change the code. They may merge their own changes without a second review.</li>
<li><strong>Reviewers</strong> check and merge pull requests from everyone else. There is one exception: a pull request that only adds apps to the list merges by itself when it passes every automatic check. Such a listing is data: it has no field for scripts or commands. <a {TO_REPO} href="{REPO}/blob/main/CONTRIBUTING.md#how-a-new-app-is-checked">How a new app is checked</a>.</li>
<li><strong>Approvers</strong> decide what SignPath signs: one of them must approve every signing request by hand.</li>
</ul>
<h2>How a release is built</h2>
<p>Every release is built by GitHub Actions from the <a {TO_REPO} href="{REPO}">public repository</a>, never on our own computers. The <a {TO_REPO} href="{REPO}/blob/main/.github/workflows/release.yml">release workflow</a> checks out the tag of that version, builds it with the dependency versions in <code>Cargo.lock</code>, and publishes a SHA-256 checksum next to each download. GitHub also records where each download was built. To check one, run:</p>
{verify}
<h2>Privacy</h2>
<p>Rustyard has no account, no telemetry and no background service. It does go online by itself, nearly always to GitHub:</p>
<ul>
<li><strong>The list of apps</strong>, from github.com: when the window opens, and every hour while it is open. In a terminal, when you install, replace, update or sync. As an MCP server, when an agent uses it, and then at most once an hour, plus before each install or update. The list also says which version of Rustyard is the newest, so this is the check for updates too.</li>
<li><strong>App logos</strong>, from avatars.githubusercontent.com and raw.githubusercontent.com: the window downloads the ones it does not have yet and keeps them on your computer.</li>
<li><strong>Release details</strong>, from api.github.com: only when the list has none for an app you look at, install or update, also when the update is automatic. If you have set <code>GITHUB_TOKEN</code> or <code>GH_TOKEN</code>, this request uses it.</li>
<li><strong>Updates</strong>, only for the apps you chose to update automatically, or for Rustyard itself if you chose that. They come from the address in the app’s listing, usually on GitHub; Rustyard’s own always come from GitHub.</li>
</ul>
<p>Everything else it downloads is something you asked for: an app comes from the address in its listing, usually on GitHub. If you let Rustyard use a package manager you already have, such as WinGet or Homebrew, that program makes its own requests.</p>
<p>Like any download, a request shows the server your IP address and which file you want. Rustyard adds its own name and version, and for the list of apps a tag that says which copy you already have. It never sends your searches or the programs it finds on your computer. What GitHub does with requests is in <a href="https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement">GitHub’s privacy statement</a>.</p>
<h2>Removing Rustyard</h2>
<p>On Windows, remove it under Installed apps in Settings, or run <code>rustyard self uninstall</code>. If you installed it with a package manager, remove it there. Otherwise delete the app or the program file. The apps you installed with Rustyard stay. On Windows, <code>rustyard self uninstall --apps</code> removes them too, except those that came with an installer of their own: remove these under Installed apps.</p>
</div>
"#,
        people = listed(&people),
        verify = command("gh attestation verify <file> --repo rustyardorg/rustyard", ""),
    );
    let graph = vec![
        json!({
            "@type": "WebPage",
            "name": "Code signing policy",
            "url": format!("{SITE}/code-signing/"),
            "about": { "@id": format!("{SITE}/#app") },
        }),
        breadcrumbs(&[("Rustyard", ""), ("Code signing policy", "code-signing/")]),
    ];
    body.push_str(&json_ld(graph));
    layout(
        "Code signing policy for Rustyard, the app store for Rust software",
        "Who can change Rustyard, who has to approve code signing, how its releases are built, and what the app sends over the network.",
        "code-signing/",
        &body,
    )
}

pub(super) fn about_page(index: &Index, faces: &Faces) -> String {
    let summary = esc(&credits::summary()).replace(
        credits::EMPLOYER.0,
        &format!(r#"<a href="{}">{}</a>"#, credits::EMPLOYER.1, credits::EMPLOYER.0),
    );
    let mut body = format!(
        r#"<header class="page-head"><h1>Who makes Rustyard</h1>
<p class="intro">{summary} It is free and open source under the MIT license, and <a {TO_REPO} href="{REPO}/graphs/contributors">people outside the team</a> add apps and fixes too. <a href="/why/">Why we built it</a>.</p></header>
<ul class="people">
"#
    );
    for p in &PEOPLE {
        let mut links = Vec::new();
        if let Some(l) = p.linkedin {
            links.push(format!(r#"<a href="{}">LinkedIn</a>"#, esc(l)));
        }
        links.push(format!(r#"<a href="{}">GitHub ({})</a>"#, esc(p.github), esc(p.login)));
        let _ = writeln!(
            body,
            r#"<li id="{}">{}<h2>{}</h2><p>{}</p></li>"#,
            esc(&p.login.to_lowercase()),
            avatar(faces.team.iter().find(|c| c.login == p.login).unwrap_or(&Contributor {
                login: p.login.to_string(),
                avatar: None,
            })),
            esc(p.name),
            links.join(" · ")
        );
    }
    body.push_str("</ul>\n");
    let _ = writeln!(
        body,
        r#"<section class="block"><h2>Contributing</h2><p class="intro">Rustyard grows through the people who add apps to it.</p>{}</section>"#,
        features(&[
            (
                "plus",
                "Add an app",
                &format!(
                    r#"It takes a four-line file and a pull request. <a {TO_REPO} href="{REPO}/blob/main/CONTRIBUTING.md#add-an-app">How to add an app →</a>"#
                )
            ),
            (
                "bubble",
                "Suggest one",
                &format!(
                    r#"Know a Rust app that belongs here? <a {TO_REPO} href="{REPO}/issues/new?template=app-suggestion.yml">Suggest it in an issue →</a>"#
                )
            ),
        ])
    );
    if !faces.thanks.is_empty() {
        let grid: String = faces
            .thanks
            .iter()
            .map(|c| {
                format!(
                    r#"<li><a {TO_REPO} href="https://github.com/{0}" title="{0}" aria-label="{0}">{1}</a></li>"#,
                    c.login,
                    avatar(c)
                )
            })
            .collect();
        let _ = writeln!(
            body,
            r#"<section class="block contributors"><h2>Contributors</h2><p class="intro">Thank you to everyone who has added an app, fixed a bug or improved Rustyard.</p><ul class="faces">{grid}</ul></section>"#
        );
    }
    body.push_str(ARTWORK);
    let mut graph = vec![json!({
        "@type": "AboutPage",
        "url": format!("{SITE}/about/"),
        "name": format!("Who makes Rustyard: {}", credits::names()),
        "about": { "@id": format!("{SITE}/#app") },
        "mainEntity": PEOPLE.iter().map(|p| json!({ "@id": person_id(p) })).collect::<Vec<_>>(),
    })];
    graph.extend(PEOPLE.iter().map(person_ld));
    graph.extend(rustyard_ld(rustyard_version(index)));
    graph.push(breadcrumbs(&[("Rustyard", ""), ("About", "about/")]));
    body.push_str(&json_ld(graph));
    layout(
        "About Rustyard: the team behind the open-source Rust app store",
        &format!(
            "Rustyard, the free, open-source Rust app store, is a team effort by {}, AI engineers at {}. They started it together.",
            credits::names(),
            credits::EMPLOYER.0
        ),
        "about/",
        &body,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_files::llms;
    use crate::test_support::{main_of, page_at, thanks, without_tags};
    use rustyard_core::registry::bundled;

    #[test]
    fn the_about_page_thanks_each_contributor_with_their_picture() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        assert!(!about_page(&index, &Faces::default()).contains("Contributors</h2>"));
        let faces = Faces {
            team: Vec::new(),
            thanks: thanks(),
        };
        let about = about_page(&index, &faces);
        assert!(about.contains(
            r#"<li><a referrerpolicy="origin" href="https://github.com/Squirreljetpack" title="Squirreljetpack" aria-label="Squirreljetpack"><img class="avatar" src="/avatars/0a1b2c3d4e5f6071.png" width="40" height="40" alt="" loading="lazy"></a></li>"#
        ));
        assert!(about.contains(
            r#"<li><a referrerpolicy="origin" href="https://github.com/erkamyaman" title="erkamyaman" aria-label="erkamyaman"><span class="avatar" aria-hidden="true">E</span></a></li>"#
        ));
    }

    #[test]
    fn team_cards_show_each_persons_picture_or_first_letter() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let mut faces = Faces::default();
        faces.team.push(Contributor {
            login: PEOPLE[0].login.to_string(),
            avatar: thanks()[0].avatar.clone(),
        });
        let about = about_page(&index, &faces);
        let card = |p: &Person| {
            let id = format!(r#"<li id="{}">"#, p.login.to_lowercase());
            about
                .split(&id)
                .nth(1)
                .unwrap()
                .split("</li>")
                .next()
                .unwrap()
                .to_string()
        };
        assert!(card(&PEOPLE[0]).starts_with(r#"<img class="avatar" src="/avatars/0a1b2c3d4e5f6071.png""#));
        for p in &PEOPLE[1..] {
            assert!(
                card(p).starts_with(r#"<span class="avatar" aria-hidden="true">"#),
                "{}",
                p.login
            );
        }
    }

    #[test]
    fn agents_page_invites_builders_and_app_makers() {
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let html = agents_page(&index);
        assert!(html.contains(r#"<h2 id="build">Build on Rustyard</h2>"#));
        assert!(html.contains(r#"<h2 id="badge"><img class="px""#));
        assert!(llms(&index).contains("## For app makers"));
        assert!(html.contains(&format!(r#"<a href="{GLAMA_CONNECTOR}">"#)));
    }

    #[test]
    fn the_readme_links_to_the_code_signing_policy() {
        let readme = include_str!("../../../../../README.md");
        assert!(readme.contains(&format!(r#"<a href="{SITE}/code-signing/">Code signing policy</a>"#)));
    }

    /// Change this test together with [`SIGNING_STATUS`] when signing starts.
    #[test]
    fn no_page_says_the_windows_files_are_signed_before_they_are() {
        let policy = page_at("code-signing/");
        let text = without_tags(main_of(&policy));
        assert!(text.contains("not code-signed yet"), "{text}");
        assert!(text.contains("have not accepted us yet"), "{text}");

        // The sentence SignPath asks for is a promise so far, not a fact.
        let sentence = "Free code signing provided by SignPath.io, certificate by SignPath Foundation";
        assert_eq!(text.matches(sentence).count(), 1, "{text}");
        let paragraph = text.lines().find(|l| l.contains(sentence)).unwrap();
        assert!(
            paragraph.find("Once they accept us") < paragraph.find(sentence)
                && paragraph.contains("Once they accept us"),
            "{paragraph}"
        );

        for path in ["code-signing/", "get/", "why/", ""] {
            let html = page_at(path);
            // With the tags too, for the description in the page's head.
            let seen = format!("{html}\n{}", without_tags(&html)).to_lowercase();
            for claim in [
                "windows files are signed",
                "windows files are code-signed",
                "windows build is signed",
                "windows build is code-signed",
                "signed by signpath",
            ] {
                assert!(!seen.contains(claim), "/{path} says “{claim}”");
            }
        }
    }

    #[test]
    fn the_code_signing_policy_names_the_exceptions() {
        let policy = page_at("code-signing/");
        let text = without_tags(main_of(&policy));
        let missing: Vec<&str> = [
            // pgrust's macOS file is on pgrust.com.
            "nearly always to GitHub",
            "They come from the address in the app’s listing",
            // An automatic update asks for release details too.
            "an app you look at, install or update",
            // `install::remove` runs no uninstaller for `Method::Assisted`.
            "except those that came with an installer of their own",
        ]
        .into_iter()
        .filter(|exception| !text.contains(exception))
        .collect();
        assert!(missing.is_empty(), "not on the page: {missing:?}");
    }

    #[test]
    fn the_code_signing_policy_names_everyone_who_has_a_role() {
        let policy = page_at("code-signing/");
        assert!(policy.contains("<h1>Code signing policy</h1>"));
        let main = main_of(&policy);
        for p in &PEOPLE {
            let person = format!(r#"{} (<a href="{}">{}</a>)"#, p.name, p.github, p.login);
            assert!(main.contains(&person), "no {person}");
        }
        for role in ["Committers", "Reviewers", "Approvers"] {
            assert!(main.contains(&format!("<li><strong>{role}</strong>")), "no {role}");
        }
    }

    #[test]
    fn rustyard_structured_data_names_its_version_and_download() {
        let app = rustyard_ld("1.2.3")
            .into_iter()
            .find(|v| v["@type"] == "SoftwareApplication")
            .unwrap();
        assert_eq!(app["softwareVersion"], "1.2.3");
        assert_eq!(app["downloadUrl"], format!("{SITE}/get/"));
        assert!(app["description"].as_str().unwrap().contains(REPLACES));
    }
}
