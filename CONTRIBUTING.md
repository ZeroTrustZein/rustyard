# Contributing

Rustyard grows through the people who add apps to it. Thank you for helping.

| I want to | Go to |
| --- | --- |
| Add an app | [Add an app](#add-an-app) |
| Suggest an app without writing a file | [Open an app suggestion](https://github.com/rustyardorg/rustyard/issues/new?template=app-suggestion.yml) |
| Say what an app can do | [Say what an app can do](#say-what-an-app-can-do) |
| Look up a manifest field | [Manifest reference](#manifest-reference) |
| Change Rustyard's code | [Work on Rustyard](#work-on-rustyard) |
| Pull a bad release (maintainers) | [Maintainers](#maintainers) |

## Add an app

Any open-source app where Rust is the main language, or the second largest, can be listed. Yours or one you like.

1. **Create `registry/apps/<id>.toml`.** The file name is the app's id: lowercase letters, digits, `-`, `_` or `.`.

   ```toml
   name = "ripgrep"
   repository = "https://github.com/BurntSushi/ripgrep"
   alternatives_to = ["grep", "ag", "ack"]
   category = "terminal"
   ```

   That is all most apps need. Description, license, stars, releases and download files come from GitHub.

2. **Open a pull request.** CI [checks the app](#how-a-new-app-is-checked) and comments with what Rustyard installs on each platform and what each check found. Read it: that is what people will get.

When the free checks pass, a maintainer looks at the pull request and adds the `merge` label: Claude then reads the source, and the pull request merges once CI is green. If you make the app (you own its repository, are a public member of the organisation that does, or uploaded its release files) and a check needs work, the comment mentions you with what would help it pass. When a check cannot decide, a maintainer looks. Once merged, the app is on [rustyard.store](https://rustyard.store) and in the app, with a **★ Star on GitHub** button on its page. The page also has a **Listed on Rustyard** badge to copy into the app's README.

If the repository has a [funding file](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/displaying-a-sponsor-button-in-your-repository) (`.github/FUNDING.yml`, `FUNDING.yml` or `docs/FUNDING.yml`, else the one in the owner's `.github` repository), the app's page also gets a **Support** box linking to those pages. The money goes straight to the project; Rustyard never handles it. The links come only from that file, which the project's makers control, so a manifest cannot add or change them. Custom links must be https.

To run CI's check yourself first:

```
GITHUB_TOKEN=... cargo run -p rustyard-core --bin rustyard-registry -- check registry <id>
```

### What CI rejects

- Unknown fields. A manifest is data only, with no way to run scripts or commands.
- A repository with no license. A license GitHub does not recognise is checked by the reviewer.
- Rust under 30% of the code, or not the largest or second-largest language.
- An app that is already listed, under the same repository or a name that differs only in case.
- More than one release file that could match a platform. Fix it with an [`asset_pattern`](#platform-overrides).
- No way to install it on any platform.

### New projects

A repository is **established** when it has 1,000+ stars, or 100+ stars and is at least 6 months old. Every other app is a **New project**:

- CI scans its files on VirusTotal when it is submitted, so you don't have to. A file several engines flag is not listed. A file only Microsoft Defender flags goes to a maintainer, because one engine alone is often wrong.
- Without the [Verified build](#verified-build) badge, each later release is offered only once VirusTotal has scanned its files and found them clean. Until then, which is at most a day, Rustyard keeps offering the previous release.
- Each later release is compared with the one before: if its files were made less verifiably (a person uploaded them where GitHub Actions did before, or GitHub stopped attesting them), Rustyard keeps offering the previous release until a maintainer accepts it.
- Rustyard labels it New project. Before installing, it shows people its stars, age, publisher, when the release came out if that was this week, and a link to the file on VirusTotal.
- The label goes away once the repository is established.

### Verified build

Rustyard shows a **Verified build** badge on an app whose every downloaded file came from GitHub Actions in its own repository: GitHub attests the file's build, or GitHub Actions uploaded it from a tag on the default branch. The registry checks each new release, so the badge follows the release Rustyard offers. An app without it is still listed, labelled **Unverified build**: nothing shows its files were built from the source the checks read. A repository with at least 10,000 stars that is more than a year old is labelled **Large repo** instead: so many people use it that a bad release would be noticed quickly. Both labels show on the app's page only. App lists show just the Verified build badge, and the front page's popular picks show none of the three. For Unverified build, **Open issue** on the app's page in Rustyard and on rustyard.store opens a GitHub issue in the app's repository, filled in with what the label means and how to clear it. Vulnerable dependencies has the same.

To get it, build your release files in GitHub Actions and attest them with [`actions/attest-build-provenance`](https://github.com/actions/attest-build-provenance). Rustyard then also tells people the file was built by GitHub Actions in your repository.

### Vulnerable dependencies

The registry reads each release's `Cargo.lock` and compares it with the [RustSec advisory database](https://rustsec.org). Rustyard labels the app **Vulnerable dependencies** when the release uses a crate with a serious vulnerability (one reachable over the network that can expose or change data) when the advisory and a fixed version of the crate both came out at least 3 months before the release. Most apps use some crate with a recent advisory, so newer ones are left out: the label is for a project that had time to update and did not. Only crates the app's own package depends on count, not those of other packages in the same workspace, such as a server or a test tool. Update the crates and make a new release to remove it.

### How a new app is checked

A pull request that adds an app, or points one at another repository, gets these checks. Each one passes (✅), waits (⏳), needs a maintainer (👀) or fails (❌). Only signs of malware stop it: a file VirusTotal flags, or source the source review finds malicious or suspicious. The other checks inform and do not stop the listing. What they find is noted (⚠️): red flags, crates from outside crates.io that nothing compared, what a program does in the sandbox, a crate with a serious known vulnerability, and weaknesses the source review mentions. What could not be confirmed shows ➖: where the app comes from (Provenance, Publisher), whether its programs match the source (Build match), and a sandbox with no Linux program to run. Without a passing Provenance check the app is labelled [Unverified build](#verified-build). Other advisories and yanked crates are not reported.

| Check | What it looks at | Passes when |
| --- | --- | --- |
| Provenance | Where each release file came from | GitHub attests the build, or GitHub Actions uploaded the file from a tag on the default branch |
| Publisher | The account that owns the repository (new projects) | The account is at least 90 days old and has a track record: 10+ followers, or another repository of its own (not a fork) at least 90 days old |
| VirusTotal | Each file (new projects) | No engine flags it, or at most two engines other than Microsoft Defender. Defender alone needs a maintainer |
| Dependencies | `cargo-deny` on the source at the release tag, and each crate the app builds from a copy in its repository (`[patch]`, `[replace]` or `.cargo/config.toml`), compared with the crates.io release it says it is | Every crate is from crates.io or a copy of a crates.io release, and the source review reads what each copy changes. Anything else, and serious known vulnerabilities (reachable over the network, with high impact on the data the app handles), are noted (⚠️) |
| Red flags | Fixed rules over the source: credential stores named in code that sends data out, request catchers (webhook.site and the like), build scripts or macros that reach the network or start a shell, scripts that run what they decode, long base64 or hex blobs | None of them matches, and every file was read. A match, a file over 2 MB or one that is not text is noted (⚠️) |
| Build match | The crate paths compiled into each downloaded program, read without running it | Every crate is in the source's `Cargo.lock`, so the programs were built from what the other checks read. When it cannot tell, or a crate is missing, it shows ➖ and the app is listed as an Unverified build |
| Source review | When a maintainer adds the `merge` label, and unless another check failed, Claude reads the source at the release tag for signs of malware: build scripts, macros, install scripts, release workflows, code that uses the network, other programs or files, and what each copied crate changes | Nothing looks like malware. Weaknesses, risky features and files it could not read are noted (⚠️). Suspicious code needs a maintainer (👀) and clear malware fails (❌) |
| Sandbox run | The Linux x86-64 programs, run with `--help`, `--version` and no arguments, with no network and fake credentials (SSH keys, cloud and browser logins, wallets) in the home folder. It names each address a program tries to reach and each host name it looks up, and keeps the traces as the run's `sandbox-traces` artifact for 7 days | No network, no other programs, no startup files, and the fake credentials stay untouched. Anything else is noted (⚠️). With no Linux x86-64 program, or none that starts, it shows ➖ |

The checks read the source and download the files; none of them builds your code, and only the sandbox runs it. A pull request that only adds apps, with every check passed, ⚠️ or ➖, merges once CI passes. It may also add the programs those apps replace to `registry/incumbents.toml`. One that changes a listed app, or changes or removes a program already in `incumbents.toml`, always waits for a maintainer.

### Releases

Rustyard offers your latest stable release, the one GitHub marks as Latest, within a day of publishing it. Pre-releases and drafts are never offered.

## Say what an app can do

App pages on the site, in the app and in the API show what an app can do, such as GPU rendering or Vim keybindings, with the project's own words as proof. Search uses the same data: words that name a feature rank apps known to have it higher, and `rustyard search --need` lists only those apps.

- The features are listed in [`registry/features.toml`](registry/features.toml).
- What one app has goes in `registry/claims/<id>.toml`, where `<id>` is the app's id.

### Write a claim

```toml
[gitignore-aware]
state = "yes"
source = "extracted"
evidence = "https://github.com/BurntSushi/ripgrep/blob/3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f/README.md"
quote = "By default, ripgrep will respect gitignore rules and automatically skip hidden files/directories and binary files."
```

| Field | What to write |
| --- | --- |
| `state` | `yes`, `partial`, `plugin` (with a plugin for the app), `planned` or `no` |
| `source` | `extracted` for words read from the project's pages, by you or by an AI. `author` when you make the app. `upstream` for the project's own metadata, such as its GitHub topics or description. `maintainer` is for Rustyard's maintainers |
| `evidence` | An https page in the app's GitHub repository, or on a site listed in `sites`, at most 300 characters. Link to a commit rather than a branch, so the page still says the same later |
| `quote` | The words on that page, word for word, on one line of at most 240 characters. Needed unless `source = "maintainer"` |
| `checked` | The day a person opened the page and agreed, as `YYYY-MM-DD`. Leave it out otherwise |
| `note` | Optional: one plain line of at most 240 characters |
| `os` | Optional: the systems it holds on when not all (`windows`, `macos`, `linux`) |
| `sites` | Optional, at the top of the file: the project's own sites that evidence may be on, such as `sites = ["https://wezterm.org"]`. Each is `https://` and a host with no path. Shared code hosts such as `https://github.com` are not the project's own site |

Rules:

- **Quote exactly.** Copy the words from the page; don't reword them, and don't quote another project or a review.
- **Match the description.** The quote must say the app has the feature as its `description` in `features.toml` defines it, not something close to it.
- **Unknown is never "no".** Leave a feature out when you don't know. A `no` needs a quote where the project says so.
- **Partial, not yes,** for a feature that is experimental, off until you turn it on, or reached only through a separate program (add a `note`). `plugin` is only for plugins the app itself loads.
- **AI-drafted claims are welcome** when every quote is exact. Every claim says "not checked" until a person opens its page and sets `checked`.

### Draft claims from a README

The registry tool can draft claims for you. It uses no AI: it looks for sentences in the app's README and GitHub topics that name a feature the way search reads them. It needs an index for the list of apps:

```
curl -sO https://rustyard.store/api/v1/index.json
GITHUB_TOKEN=... cargo run -q -p rustyard-core --bin rustyard-registry -- suggest registry index.json <id>...
```

- It prints drafts as TOML, each with the heading its sentence is under. With no ids, it drafts for every app.
- `--write` adds them to the end of `registry/claims/<id>.toml` without touching what is there, and writes nothing if the file would then fail the checks.
- A draft is only `yes`, or `planned` for unchecked tasks (`- [ ]`) and roadmap sentences. It never drafts `no`, `partial` or `plugin`.
- It skips features the app already has a claim for; sentences that say the app lacks or dropped a feature, or gets it from a plugin; experimental and paid features; sections about limits, comparisons and installing; code; READMEs that are not Markdown; and topics that don't say what the app does.

**Drafts are a start, not claims.** About 3 in 10 use a feature's word in another sense, such as Markdown export for Markdown support. Open the page, read each sentence, fix the state and delete what is wrong before you commit.

### Check the quotes

```
cargo run -q -p rustyard-core --bin rustyard-registry -- quotes registry [<id>...]
```

- It fetches each evidence page and looks for the quote, word for word, in the text a reader sees: no tags, images, link targets or Markdown marks.
- It fails when a quote is not on its page, or the page is gone. A page it cannot fetch for another reason is listed apart and does not fail the check.
- An `upstream` claim whose evidence is the repository itself (`https://github.com/<owner>/<repo>`) must quote one of its topics or words from its GitHub description.

### Add a feature

Add a `[[feature]]` to `registry/features.toml`:

```toml
[[feature]]
id = "session-restore"
name = "Session restore"
aliases = ["restore session", "reopen last session"]   # other words people search for
applies_to = ["development", "productivity", "terminal"]   # leave it out for all categories
description = "Reopens the windows, tabs and files you had open when you last quit."
```

- `applies_to` lists categories from `data`, `development`, `games`, `productivity`, `server`, `social`, `system` and `terminal`.
- `description` is one plain line of at most 240 characters.
- Name a feature by what it is, not what it lacks ("Telemetry-free", not "No telemetry"), so "Telemetry-free: No" still reads clearly.
- A renamed feature keeps its old id in `renamed_from`. When the meaning changes, give it a new id instead.

Search reads names and aliases in every query, so choose them with care:

- Each alias is a phrase people type for this feature, not an ordinary word with other meanings: "task runner", not "tasks".
- A plural ending in "s" and a long word ending in "ing" are read like their stem, so "split pane" and "split panes" are one alias. Other plurals ("sql queries") need their own.
- No name, alias or id may be the name, an alias or the maker of a program in [`registry/incumbents.toml`](registry/incumbents.toml), so "vim" still finds what replaces Vim.
- An alias cannot be only a word search skips, such as "app", "with", "no" or "without", and cannot contain a word about replacing ("alternative", "instead", "replace", "replacement", "replaces"), since search reads those as naming a program.

To see how a query reads, run `rustyard resolve <words>`, or use `resolve_features` on either [MCP server](docs/MCP.md#features) or [`/v1/resolve`](docs/API.md#read-words-as-features).

### Check your changes

The Registry workflow checks both files. To check them yourself:

```
cargo run -q -p rustyard-core --bin rustyard-registry -- validate registry
```

## Manifest reference

### Optional fields

```toml
id = "jj"                    # when it should differ from the file name
description = "..."          # replaces the GitHub description
icon = "https://raw.githubusercontent.com/<owner>/<repo>/HEAD/logo.png"
                             # square PNG or JPEG; organisations get their avatar,
                             # and personal repos get an icon found in the repo
                             # (an `icons/` folder, `icon.png`, `<app>-icon.png`)
binaries = ["rg"]            # programs to put on PATH (detected when left out)
gui = true                   # a windowed app
kind = "application"         # or "library" / "framework": searchable, never installed
unofficial = "Instagram"     # an unofficial client of this service
keywords = ["slides", "pptx"]  # up to 12 words people search for that the name
                             # and description don't contain

[packages]                   # package names, for people who use a package manager
homebrew = "ripgrep"
homebrew-cask = "zed"
winget = "BurntSushi.ripgrep.MSVC"
scoop = "ripgrep"
flatpak = "org.wezfurlong.wezterm"
apt = "ripgrep"
dnf = "ripgrep"
pacman = "ripgrep"
cargo = "ripgrep"            # crate name; without it, Cargo is never used
cargo-binstall = "ripgrep"
```

List a package only after finding it in that manager's own source (winget-pkgs, formulae.brew.sh, Flathub, crates.io and so on) and checking that it points to the app's repository. The same name is not enough: `rage` on Arch Linux is a video player, not the encryption tool.

### Alternatives

`alternatives_to` names programs from [`registry/incumbents.toml`](registry/incumbents.toml). Add a program there if it is missing, with the command names (and for windowed programs the app menu names) that show it is installed. Give it a `maker` when the company's name isn't part of the program's (`maker = "JetBrains"` for IntelliJ IDEA), so searching for the company finds what replaces it.

A plain name means a full replacement. When it replaces only part of a program, mark it `partial` and fill in the same three things every time, so "partial" means the same on every app:

```toml
alternatives_to = [
  "httpie",
  { name = "curl", relation = "partial",
    notes = "Covers HTTP requests. Missing: FTP, SMTP and the other protocols curl speaks. Keep curl if you script those.",
    compared_on = "linux",
    checked = "2026-12-18" },
]
```

| Field | What to write |
| --- | --- |
| `notes` | What is missing compared with the program it replaces, and when people should keep that program. |
| `compared_on` | The system you compared them on: `windows`, `macos` or `linux`. |
| `checked` | The day you last checked the comparison, as `YYYY-MM-DD`. Update it when you check again. |

CI requires all three on every partial alternative a pull request adds or changes. Older entries without them are left as they are until someone edits them. Rustyard shows "Compared on Linux, checked 2026-12-18." after the notes.

Be honest. Don't claim an app is better because it is written in Rust, and say when people should keep what they have.

An unofficial client of someone else's service must set `unofficial` to the service's name. Rustyard labels it and says it is not made or approved by that service. Say in its notes what users risk, such as their account being restricted.

### Partly Rust

When Rust is the second-largest language, the app is labelled **Partly Rust** with its share of Rust. Oxidize names it but never suggests it as a replacement. The registry reads this from GitHub; a manifest can't set it.

### Platform overrides

For apps whose release files Rustyard can't match on its own, add `[install.windows]`, `[install.macos]` or `[install.linux]`:

| `type` | Means |
|---|---|
| `github-release` | Pick from the latest release; narrow it with `asset_pattern` |
| `zip`, `tar.gz`, `tar.xz`, `binary`, `appimage`, `dmg`, `pkg`, `msi`, `exe`, `deb`, `rpm` | The same, but the file must be this format (`exe` is a setup program) |
| `url`, or a format above with `url` | Download a fixed HTTPS URL; add `sha256` to pin it |
| `homebrew`, `homebrew-cask`, `winget`, `scoop`, `flatpak`, `apt`, `dnf`, `pacman`, `cargo`, `cargo-binstall` | Use that package manager, with `package` |

```toml
[install.windows]
type = "binary"
asset_pattern = "Alacritty-*-portable.exe"   # wildcards * and ?, any case
arches = ["x86_64"]                          # when the file names don't say

[install.macos]
type = "homebrew"
package = "gitui"
```

Without `arches`, a pattern counts for every CPU of that system, which is right for universal macOS builds.

An override is the only source Rustyard uses on that system: if the release has no matching file, the install stops instead of trying package managers. Leave the override out when a package manager should be the fallback.

## Work on Rustyard

```
cargo build --release                                     # app and CLI
cargo build --release -p rustyard --no-default-features   # CLI only
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Linux needs `libxkbcommon-dev` and `libwayland-dev` to build the app. CI runs the checks on Windows, macOS and Linux.

- **Keep it small.** A new dependency, module or abstraction needs a reason a reviewer can check. Say it in the pull request.
- **No AI decides installs.** Discovery and installation follow fixed rules.
- **Adding an app never needs Rust code.** Teach the file matcher a general naming rule instead, with a test in `crates/core/src/assets.rs`.
- **Be honest in the UI.** If Rustyard can't verify, automate or undo something, it says so.
- **Don't break the API.** The JSON in `crates/core/src/api.rs` only gains fields. Update `site/openapi.json` in the same change.

Crates, dependencies, the macOS app bundle and signing: [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md). How it all fits together: [docs/HOW-IT-WORKS.md](docs/HOW-IT-WORKS.md).

### Pull request titles

Pull requests are squash-merged, and the title decides the release:

| Title | Release |
| --- | --- |
| `feat: …` | minor (0.3.5 → 0.4.0) |
| `fix: …`, `perf: …` | patch (0.3.5 → 0.3.6) |
| `docs:`, `ci:`, `chore:`, `refactor:`, `test:`, and the scopes `registry`, `app-check`, `review`, `ci` and `site` | none |
| `BREAKING CHANGE:` in the body | major |

A new app needs no release: installed copies get it from the registry index within minutes of the merge. Use those scopes only when the installed program stays the same. A change to how Rustyard itself reads or shows registry data is `fix: …` or `feat: …`, or has the scope of the part it changes, such as `fix(app): …`.

Releases are automatic: the version, tag, signed binaries and every package channel ([packaging/README.md](packaging/README.md)). Don't change the version by hand.

## Maintainers

Every pull request that adds an app carries one label that says whose turn it is, once the New app check has run:

| Label | Whose turn |
| --- | --- |
| `waiting on author` | The contributor's: the check found something to fix, or a maintainer asked for changes. |
| `waiting on maintainer` | A maintainer's: to decide what the check could not, or to add `merge`. |

Triage also gives it one star band (`0-100 stars`, `100-1k stars`, `1k-10k stars` or `10k+ stars`): the band of the least-starred app it adds. The other labels a maintainer uses are `merge`, `hold` and `recheck`, described below.

A maintainer who asks for changes adds `waiting on author`. It comes off when the contributor pushes or comments. A comment from anyone outside the team, such as the person who suggested an app a maintainer added, hands the turn back to the maintainers. While it is on, the check's re-runs leave it in place.

A pull request merges when a maintainer adds the `merge` label. That run has Claude read the source of each app's release, or reuses its review of the same release. The pull request merges once CI passes if it only adds apps, no check failed (❌) and the source review is clean. One that changes more than that is merged by hand, and the check's comment names the other files. Adding the label accepts everything else a maintainer was asked to decide (👀), such as a single antivirus engine flagging a file. A first-time contributor's CI runs wait for a maintainer's approval; for a pull request that only adds apps (and to `incumbents.toml` only programs those apps name in `alternatives_to`), the check approves them itself, since it changes only registry data and they run `main`'s code. Just before merging, it checks the pull request against the current `main` with `.github/app-check/fits-main.sh`, because other merges may have made it a duplicate or a conflict. When it does not merge, it comments why and takes the label off, so it can be added again once that is fixed. Before merging a registry pull request by hand, run the same check: `bash .github/app-check/fits-main.sh <number> target/debug/rustyard-registry` after `cargo build -p rustyard-core --bin rustyard-registry`. To stop the merge, add the `hold` label or take `merge` off. To check a listed app again, open a pull request that changes its manifest and add the `recheck` label: the New app check then reviews it as if it were new, and the pull request waits for a maintainer. To run the New app check once more on a pull request whose app manifests are all new, add the `recheck` label: the check takes it off when it finishes, so it can be added again. A push that changes no manifest, such as merging `main` into the branch, keeps the last verdict instead of checking again. A check that waits runs again on its own (the New app recheck workflow, hourly). The check's CI job fails only when a check fails (❌); when a maintainer decides (👀), it passes and the label says whose turn it is. The source review needs the `ANTHROPIC_API_KEY` secret and VirusTotal the `VIRUSTOTAL_API_KEY` secret; without them those checks ask for a maintainer. Claude is paid for, so the source review runs only when a maintainer adds the `merge` label. While the check waits for another check, such as VirusTotal still scanning, the label stays on and the hourly re-run finishes it. Every run reuses the pull request's last review of the same release (the same repository and release commit), so a push, a re-run or adding `merge` again does not pay for it twice; without one, a run without the label leaves the review paused (👀). Reviews are kept for 30 days as an artifact of the run that made them.

[`registry/security.toml`](registry/security.toml) pulls releases and accepts upstream changes. A merge publishes a new index within minutes.

```toml
[[block]]                    # never offer this
app = "example"
versions = ["v1.4.0"]        # leave out versions and sha256 to pull the whole app
sha256 = ["<64 hex digits>"] # optional: one exact file, if it was swapped
reason = "v1.4.0 was uploaded from a compromised account."   # shown to people who have it
date = "2026-12-17"

[[accept]]                   # a change you have checked, from the alert issue
app = "example"
repo_id = 123456789          # and/or owner_id, version, or sha256 = ["<new file's hash>"]
```

When an app's repository is re-created, changes owner, has a release file replaced, or a new project's release was made less verifiably than the one before, the registry keeps offering the previous release and opens a `Registry alert: <id>` issue. Check what changed, add an `[[accept]]` or a `[[block]]`, and close the issue. Smaller changes, such as a release without checksum files, are only noted in the Registry workflow's log.
