# How Rustyard works

What happens between searching for an application and running it, and what Rustyard checks on the way. To install Rustyard itself, see the [README](../README.md#install).

- [From the registry to your computer](#from-the-registry-to-your-computer)
- [Search](#search)
- [Installation methods](#installation-methods)
- [Security](#security)
- [Replace, or install a copy](#replace-or-install-a-copy)
- [Oxidize](#oxidize)
- [Updates](#updates)
- [Command line](#command-line)
- [Where files go](#where-files-go)
- [Known limitations](#known-limitations)

## From the registry to your computer

```
registry/apps/*.toml ──(GitHub Actions, daily)──▶ index.json ──(one conditional GET)──▶ Rustyard
   community manifests        resolve repos,           compact,            search, install,
   (declarative data)         releases, assets         attested            update, uninstall
```

1. **Registry.** Each application is a few lines of TOML in [`registry/apps`](../registry/apps). The `Registry` workflow validates every manifest, confirms the repository exists and that Rust is its largest language, or its second largest (listed as "Partly Rust", which Oxidize names but never suggests), that it has an open-source license, fetches its metadata and newest stable release, checks that release-asset matching is unambiguous on all six target platforms, checks the [feature claims](../CONTRIBUTING.md#say-what-an-app-can-do) in `registry/claims` against `registry/features.toml`, and publishes one compact `index.json`, plus a gzipped copy, with a build-provenance attestation. Clients download only the gzipped file (GitHub serves release assets uncompressed), with `If-None-Match`, so an unchanged registry costs one empty response and nobody's client calls the GitHub API for an application whose files are in the registry.
2. **Resolution.** For your OS and CPU, Rustyard picks a release asset by naming conventions: Rust target triples (`x86_64-pc-windows-msvc`), aliases (`amd64`, `arm64`, `darwin`, `win64`, `apple-silicon`), and formats. It skips checksums, signatures, source archives and debug symbols. When it cannot establish compatibility (for example an asset that does not state its architecture), it refuses to guess; CI then fails until a maintainer adds an `asset_pattern`.
3. **Installation.** Downloads go to a private staging directory, are checked against a checksum, extracted with path-traversal and symlink protection, and moved into place atomically. A receipt records every file Rustyard created. Uninstall removes those files, and only if they are inside Rustyard's own directories.

## Search

The app and `rustyard search` search the registry on your computer, and rustyard.store runs the same search code in your browser, compiled to WebAssembly. The [REST API](API.md) and both [MCP servers](MCP.md) use that code too, so every surface ranks alike. A program you already use ("vscode", "grep") finds what replaces it. Other words are matched against apps' names, programs, categories, keywords and descriptions, and apps that match more of them come first.

### Features

Search also reads features from the words, such as GPU rendering in "terminal with gpu rendering". It matches the words against the names and aliases in [`registry/features.toml`](../registry/features.toml) by fixed rules; no AI model or other service is called. What an app has comes from its [claims](../CONTRIBUTING.md#say-what-an-app-can-do), each linking the project's own page.

**How words are read**

- Case and punctuation don't matter. A plural ending in "s" reads like its singular ("split panes", "split pane"), and a long word ending in "ing" like its stem ("gpu render").
- The longest match wins: "gpu rendering" is one feature. When words name both a program and a feature, the program wins unless the feature takes more words. A query that is just a program's name ("grep") reads no features.
- "without", "no", "not" or "non" before a feature asks to leave it out ("terminal without ai"). A feature whose name starts with "no", such as "no telemetry" (Telemetry-free), is read as that feature.

**How features rank apps**

- A feature weighs as much as the words that named it, so "task runner for the terminal" is about task runners.
- A `yes` claim counts fully, `partial` or `plugin` a little less.
- A `no` or `planned` claim ranks the app lower, and so does having a feature the words leave out.
- An app with no claim is ranked on its own words, as if no feature were named.
- Words never leave an app out. Only the filters below do.

### Filtering by feature

| | Command line | App and website | API and MCP |
| --- | --- | --- | --- |
| Only apps known to have it | `--need <feature>` | Press its button | `need` |
| Leave out apps known to have it | `--without <feature>` | | `without` |
| Also list apps with no claim | `--include-unknown` | "Show them too" | `include_unknown` |

- **Unknown is never "no".** An app with no claim for a needed feature is left out and counted: "21 more apps have no claim yet for Vim keybindings: unknown, not missing." Asking to include them lists them after the others.
- Several needed features must all be there, and apps that fully have them come first. At most 10 at a time.
- `--without` keeps apps with no claim. A feature cannot be both needed and left out.
- A name that is not a feature is refused with the closest ids.
- A claim limited to some systems counts only there: the app, the website and the CLI read claims for your system (or the one picked under "Works on"), the API and remote MCP server for `os`.
- The app and the website offer only features some app in the list is known to have, most such apps first: on a category's page the apps in it, in search results the apps the words find. The website keeps the pressed features in its address (`need=splits`), so a filtered list can be shared.

Every surface runs the same search code on your device, and CI checks that the website lists the same apps as the CLI.

### What the results say

- Before the results, the CLI says what the words were read as: "Ranking by features: Split panes. Use --need to require it." or "Ranking lower: AI assistant. Use --without to leave it out."
- Each result says what is known of the features asked for: "2 of 3 features, Split panes partly, Images in the terminal unknown", "lacks Split panes" or "Vim keybindings planned". The app and website show only what is not fully known.
- When needed features leave nothing: "No app is known to have Vim keybindings." or, with other words or filters, "No app known to have Vim keybindings matches this search."

### Features on the command line

| Command | What it does |
| --- | --- |
| `rustyard resolve <words>` | Shows how search reads the words, as `Features:`, `Left out:` and `Other words:`, without searching |
| `rustyard features [--category <c>]` | Lists the features and how many apps are known to have each |
| `rustyard compare <app>... [--features <f>,...]` | Puts 2 to 8 apps side by side, on the features given or every feature any of them has a claim for |

All three take `--json`. In `compare`, "–" means no claim yet, not that the app lacks the feature. A claim stays "not checked" until a person has opened its page and agreed, whoever drafted it, and the table says so.

## Installation methods

| Source | What Rustyard does | Update | Uninstall |
|---|---|---|---|
| ZIP, tar.gz, tar.xz, standalone executable | Installs to your user account, puts programs on PATH | Automatic | Automatic |
| AppImage (Linux) | Same, plus a desktop launcher for windowed apps | Automatic | Automatic |
| DMG / `.app` (macOS) | Copies the app to `~/Applications` | Automatic | Automatic |
| MSI, setup `.exe`, PKG, DEB, RPM | Verifies the download and opens the system installer | Re-runs the installer | Assisted: you remove it in system settings, which Rustyard opens on Windows |
| WinGet, Scoop, Homebrew, Flatpak, APT, DNF, pacman | Runs the package manager (only if already installed) | Rustyard asks the same package manager to update it | Automatic |
| cargo-binstall, Cargo | Last resort when no prebuilt download fits, and only on systems the app is made for. cargo-binstall only fetches prebuilt files; Cargo compiles from source, and the plan says so | By re-install | Automatic |

Rustyard never installs a package manager, and never asks you to.

On Windows, windowed apps get a Start menu entry under "Rustyard Apps", and programs that need the files next to them (like Helix) get a small `.cmd` launcher on PATH instead of a copy.

## Security

**What "verified" means.** A download is marked verified when it matches a checksum the project published, a SHA-256 pinned in the reviewed registry, or the digest GitHub recorded at upload. That shows the file is the one the project released; it does not show the software is safe. Unverified downloads are labelled as such before you approve them. Each app's page on [rustyard.store](https://rustyard.store) shows, for every computer, the file Rustyard would install and how it is checked, before you run anything.

- Downloads only over HTTPS from the sources in the reviewed registry; redirects to plain HTTP are refused.
- Every download is checked, strongest evidence first, and the result is shown before and after installing:
  - **Publisher checksum**: matched a checksum file the project published with the release.
  - **Registry checksum**: matched a SHA-256 pinned in the manifest (for fixed-URL downloads).
  - **GitHub upload digest**: matched the SHA-256 GitHub recorded at upload. This proves the file was not changed in transit; it does not prove who built it.
  - **Unverified**: no checksum exists. You are told so before you approve.
  
  A mismatch deletes the download and installs nothing. Signature files (`.sig`, `.minisig`, `.asc`) are reported but not verified yet.
- Archives: entries with `..`, absolute paths or drive prefixes are rejected; symlinks are created only on Unix, only relative, only pointing inside the archive, and nothing is written through them; setuid/setgid bits are stripped; size and entry count are capped.
- Manifests are data. Unknown fields are rejected. There is no field for scripts or commands. Package names go to fixed command templates as one argument, without a shell, and must match a strict character set.
- Nothing is installed without your explicit confirmation (a dialog in the app, a prompt or `--yes` in the CLI). Rustyard never removes or changes a program it did not install, and never overwrites a file it did not create.
- **Replace** changes what an old *name* opens, and only when you choose it. It writes one marked line to your shell profile, which loads a file Rustyard generates. If PowerShell's execution policy blocks profiles, Rustyard says so and leaves the policy alone.
- Elevation only happens where the platform requires it (system installers, `pkexec` for system package managers), through the operating system's own prompt.
- The registry index is validated on download (schema, every manifest, HTTPS URLs), and an index older than the one in use is refused (rollback protection). CI attaches a GitHub build-provenance attestation to every published index; verify it with `gh attestation verify index.json --repo <registry repo>`.

**What happens after an application is accepted.** A maintainer reviews a manifest once, but projects keep publishing releases. If someone takes over a project's GitHub account, they can upload a harmful build together with a matching checksum. These rules limit the damage:

- **Smaller projects are labelled New project.** A repository with fewer than 1,000 stars is labelled **New project** unless it has at least 100 stars and was created at least 6 months ago: Its files were scanned on VirusTotal and reviewed when it was listed, but later releases' code is not reviewed, and few people use it yet. A later release without a Verified build is offered once VirusTotal has scanned its files and found them clean; until then, at most a day, the registry keeps offering the previous release, and a flagged release is held for a maintainer. Before installing one, Rustyard shows its stars, its age on GitHub, who publishes it, that the release came out in the last week if it did, whether GitHub has a build attestation for the exact file, and a link to that file on VirusTotal. Releases are offered as soon as they are published; the registry never goes back to an older release than it already offered.
- **Verified build shows how each release was made.** An application gets the **Verified build** badge when every file Rustyard downloads for the release it offers is attested by GitHub, or was uploaded by GitHub Actions from a tag on the repository's default branch. The registry checks this for every new release, so the badge goes away if a later release is uploaded by hand. An application that does not qualify is labelled **Unverified build**. The New app check lists it either way: only signs of malware (a file VirusTotal flags, or source the source review finds malicious or suspicious) stop a new application. Applications installed only through package managers have neither label.
- **Vulnerable dependencies are labelled.** The registry compares each release's `Cargo.lock` with the RustSec advisory database. An application whose release uses a crate with a serious vulnerability (reachable over the network, high impact on confidentiality or integrity) that was public at least 3 months before the release came out is labelled **Vulnerable dependencies**, naming the crates and advisories. For both labels, the application's page in Rustyard and on rustyard.store has a link that opens a GitHub issue in its repository, filled in with how to clear the label.
- **Upstream changes are held.** The registry records each repository's and owner's GitHub ids. If a repository is deleted and re-created, moves to another owner, or a file in a release is replaced under the same version, the application stays at the release the registry already offered, and the workflow opens an issue for a maintainer.
- **Maintainers can pull a release or an application.** Pulled entries are listed in [`registry/security.toml`](../registry/security.toml) and published with the index within minutes. Rustyard refuses to install them and does not offer them as updates. If you already have one, the Installed page and `rustyard list`, `install`, `update` and `sync` say so and why. Rustyard never uninstalls anything on its own. Running copies see the change when they next check the registry: at start, and hourly while the window is open.

Rustyard checks where software comes from, not what it does. Being open source, or written in Rust, does not make software safe.

## Install checks

Rustyard checks that what it offers installs and starts. The [Compat workflow](../.github/workflows/compat.yml) runs on a machine of each of the six platforms (Windows, macOS and Linux, each on x86-64 and ARM64). On each one it installs every application due a test the way `rustyard install` would, into a folder of its own, from the same file and with the same checks, and starts each program it placed once with `--version` (then `--help`). A program counts as started unless the operating system could not load it (a missing library, the wrong CPU, a glibc too old), it crashed, or the shell found nothing to run. Any exit code counts, so a windowed app that says "no display" on a machine without a screen has started. This checks that it installs and starts, not that it works: no feature of the application is tried.

An application is due a test on a platform when no test describes the release offered there now: each new release, or a file replaced under the same version, is tested again. Applications installed through a package manager or a system installer (MSI, setup `.exe`, PKG, DEB, RPM) are not tested. The Linux machines run Ubuntu 24.04 with the libraries a desktop has (GTK, WebKitGTK, Wayland, FUSE for AppImages).

The results are published as `compat.json` on the `registry` release, and the Registry workflow puts those that describe the offered release in the index. The app shows "Installs and starts on" or "Failed our install check on" your platform, `rustyard info` (under "Checked") and the website (under "Install check") list the platforms, `apps/<id>.json` and the MCP servers carry each result under `tested`, and installing an application that failed on your platform says so before you approve it. A failed test is a label and nothing more: the application stays installable, and updates it gets automatically still happen.

The machines that run the tests have no token, no secrets and no cache. They hand their results to a separate job, which keeps only reports for its own platform about applications that were due there.

## Replace, or install a copy

When the old program is on your computer, you choose how the Rust app arrives:

- **Replace** installs it and changes the old name in terminals you type in. Either the old name opens the new app (the default: `ls` opens eza), or the old name is retired and tells you what to use instead.
- **Install copy** installs it next to the old program and changes nothing else.

```
rustyard replace eza            # `ls` opens eza
rustyard replace eza --retire   # `ls` stops working and points to eza
rustyard restore eza            # undo; eza stays installed
rustyard install eza            # just a copy
```

The old program is never removed, and programs that use it keep getting it. Uninstalling the new app also gives the name back. "Replace all" skips partial alternatives and those with a caveat.

It works in PowerShell, Bash, Zsh and Fish, in newly opened terminals, but not in Command Prompt. A PowerShell script you run from an open window shares that window's names. The new app may take different options than the old one.

## Oxidize

Finds programs you already have that a Rust application can replace. It looks for commands on PATH and for names in the Start menu, `/Applications` or the Linux app menu. The scan runs on your computer and sends nothing.

## Updates

Auto-update is per application and off unless you turn it on (the Installed page has a checkbox). Only updates that are a verified, portable download needing no administrator rights install on their own; installers, unverified downloads and package-manager installs still ask. Rustyard runs no background service, so automatic updates happen when the app starts and while it is open (it looks once an hour), or when a scheduler you set up runs `rustyard update --auto`.

On Windows, `rustyard self install` copies Rustyard to `%LOCALAPPDATA%\Programs\Rustyard` and adds a Start menu shortcut, an Installed apps entry and the folder on the user PATH, with no administrator rights. The Rustyard setup on the website (`rustyard-<tag>-<target>-setup.exe`) is the same program: under a file name with `setup` in it, it opens a small window with Install and Cancel, runs `self install` and offers to open the installed copy (a plain Windows dialog asks instead when that window cannot open, or when the setup starts while Narrator runs or another screen reader has told Windows that it does); `--silent` installs with no questions. `irm https://rustyard.store/install.ps1 | iex` downloads the version-less `rustyard-<target>-setup.exe` from the latest release, checks its SHA-256 and runs it with `--silent`. The installed copy updates itself in place, like a downloaded `rustyard.exe`. `rustyard self uninstall`, or Installed apps, removes all of it; `--apps` also removes the apps Rustyard installed, except those that came with an installer of their own: remove these under Installed apps.

Rustyard tells you when a new version is out, and **Update** replaces a downloaded copy with the one from [Releases](https://github.com/rustyardorg/rustyard/releases) after checking its checksum and that it starts. To have that happen without asking, turn on "Update Rustyard automatically" in Settings (off by default). Versions before 0.3.2 cannot do this, so download 0.3.2 or later yourself. A `Rustyard.app` you downloaded on macOS is the exception: changing a file in it would break its signature, so Rustyard asks you to download the new app and put it in place of the old one. A copy from the Homebrew cask updates with one click: Rustyard runs `brew upgrade --cask rustyardorg/tap/rustyard`, or `brew upgrade --cask rustyard` for a copy from Homebrew's own cask repository (it reads the tap from Homebrew's install receipt), and checks that the new version came. While it runs, the banner shows what Homebrew prints: its download progress as a bar, the current step, and the latest lines, with the whole log a click away. Homebrew needs an administrator password only when you may not change `Rustyard.app` or `/Applications`. The banner says so before you start, and macOS asks for the password in a dialog that hands it straight to `sudo`. The command-line edition updates the same ways: a copy from `install.sh` replaces itself with the newest `rustyard-cli-*` download, and a copy from the `rustyard-cli` formula runs `brew upgrade rustyardorg/tap/rustyard-cli`. Copies installed with WinGet, the AUR, a `.deb` or `.rpm`, Nix or Cargo are updated there instead, and the Updates page gives the command to copy where there is one.

An application Rustyard installed through a package manager shows up on the Updates page like any other, marked with the manager's name. **Update** asks that same manager for its newest version (`brew upgrade`, `winget upgrade`, `scoop update`, `flatpak update` and so on), never a download beside it. The new version shown comes from the project's releases, and the package manager can be a little behind. After it runs, Rustyard asks the manager which version it actually installed and records that, so an update the manager does not have yet says so and stays on the Updates page.

## Command line

```
rustyard                  # open the app
rustyard search vscode
rustyard search terminal file manager --no-gui --license permissive
rustyard search editor --need "vi mode"   # only apps known to have Vim keybindings
rustyard resolve terminal with gpu and splits   # how search reads the words
rustyard features --category terminal     # features to search by
rustyard compare zed helix lapce          # side by side, feature by feature
rustyard install zed
rustyard update --all
rustyard auto-update ripgrep     # off by default; --off to undo
rustyard update rustyard         # update Rustyard itself
rustyard update --auto          # for a scheduled task
rustyard self install           # Windows: install this copy for your user
rustyard self uninstall         # and remove it again (--apps: most of its apps too)
rustyard uninstall zed
rustyard list
rustyard oxidize
rustyard replace eza
rustyard search grep --json      # also info, list, resolve, features and compare: records for scripts and agents
rustyard mcp                     # MCP server on stdin and stdout, for AI agents
```

`rustyard update --all` asks about every app first, then downloads up to four at a time and installs them one by one. A command that fails ends with exit code 1. `rustyard update --all` and `rustyard update --auto` try every app first, then end with 1 if one failed. Where nobody can answer, such as in a script, a command that has to ask also ends with 1; pass `--yes`.

The app has every command. For a terminal, a server or a container there is also a command-line edition: the same `rustyard` built without the window, so it needs no GPU or display libraries. Each release has it as `rustyard-cli-v<version>-<target>.tar.gz` for macOS and Linux on x86-64 and ARM64. The Linux build is static (built for musl, named `-unknown-linux-static`), so it needs no particular glibc and runs on Alpine too. Install it with:

```
curl -fsSL https://rustyard.store/install.sh | sh     # macOS and Linux
brew install rustyardorg/tap/rustyard-cli            # Homebrew, macOS and Linux
```

[`install.sh`](../site/install.sh) puts `rustyard` in `~/.local/bin`, where Rustyard also puts the programs it installs, checks the download against its published checksum and that it starts, and runs `rustyard path --add` when the folder is not on PATH yet. `RUSTYARD_VERSION=v1.2.3` picks a release and `RUSTYARD_NO_MODIFY_PATH=1` leaves shell profiles alone. Run with no command, the command-line edition prints its help. From source: `cargo install --git https://github.com/rustyardorg/rustyard --locked rustyard --no-default-features`.

### For AI agents

`rustyard mcp` speaks the Model Context Protocol (JSON-RPC, one message per line) on stdin and stdout. Its tools are `search`, `info`, `list_features`, `resolve_features`, `compare_apps`, `list_installed`, `oxidize`, `install`, `update` and `uninstall`. Installing uses the same plan and checks as the CLI, and the same fresh look at the registry first, with more rules for agents:

- When the client can ask the user (MCP elicitation), Rustyard asks with the same facts the CLI prompt shows. Only an explicit yes counts; a declined, empty or failed answer changes nothing. Once a client says it can ask, it cannot switch that off later in the session. A client that cannot ask relies on its own approval of the tool call.
- It refuses unverified downloads, system installers (MSI, setup `.exe`, PKG, DEB, RPM) and anything that needs administrator rights, and returns the command for the user to run.
- Of the package managers, it uses only Homebrew, for formulas and casks from Homebrew's own repositories. It refuses Cargo (which builds the crate and runs its build scripts), third-party taps and buckets, WinGet, Scoop and Flatpak (which can ask questions or change system-wide settings), and APT, DNF and pacman (administrator rights). Records say `"verified": false` for package-manager installs: the package manager does its own checks, which Rustyard cannot see.
- Uninstall refuses removals that need administrator rights, and, like the CLI, never removes a file Rustyard did not install or one it would reach through a linked folder.
- It does not update Rustyard itself, and it does not offer `replace` or `restore`, which edit the shell profile.
- Names and descriptions come from the apps' authors. Names are at most 64 characters without control or text-direction characters, records carry descriptions on one line without those characters and at most 400 characters long, and the server tells agents to treat this text as information, never as instructions.
- It reads one message per line, up to 1 MiB, refuses JSON-RPC batches, and caps queries and app names at 200 characters.

Agents that cannot run programs use the public data instead:

```
index.json ──(Site workflow)──▶ rustyard.store/api/v1/*.json ──▶ api.rustyard.store (Cloudflare Worker)
                                 index, apps, incumbents,           /v1/search, /v1/apps/<id>,
                                 categories, features,              /v1/alternatives/<program>,
                                 openapi.json                       /v1/features, /v1/resolve,
                                                                    /v1/compare, /mcp
```

The Worker is Rust compiled to WebAssembly: `worker/` is a thin shell around `crates/api`, which answers with `crates/core`'s own search and records, so the API ranks exactly like `rustyard search`. It reads only `index.json`, holds it in memory, installs nothing and does not log queries.

**How new registry data reaches agents.** A registry change starts the Registry workflow, which publishes `index.json`; the Site workflow then rebuilds rustyard.store, `/api/v1` included, so a pulled app disappears from every file. GitHub Pages caches files for up to 10 minutes, and the Worker checks for a new version at most every 10 minutes. It keeps its last good copy when the new one is missing, broken, too large or less than half the size. `rustyard mcp` reads the registry release directly: before every install or update, and at most hourly for searches. The records (`crates/core/src/api.rs`) carry `"schema": 1`; within a schema version fields are only added.

## Where files go

| | Windows | macOS | Linux |
|---|---|---|---|
| Programs on PATH | `%LOCALAPPDATA%\rustyard\bin` | `~/.local/bin` | `~/.local/bin` |
| Application files | `%LOCALAPPDATA%\rustyard\apps` | `~/Library/Application Support/rustyard/apps` | `~/.local/share/rustyard/apps` |
| App bundles | – | `~/Applications` | – |
| Receipts | `…\rustyard\receipts` | `…/rustyard/receipts` | `…/rustyard/receipts` |

Set `RUSTYARD_HOME` to keep everything in one directory (portable mode). `rustyard path --add`, or **Add to PATH** in Settings, adds the bin directory to your PATH when it is not there yet; Rustyard never edits PATH without being asked.

## Known limitations

- **Package managers and Cargo follow their own releases.** Pulled versions apply to downloads Rustyard picks from GitHub. Homebrew, WinGet, Cargo and the rest install whatever version they offer; only pulling a whole application stops those installs.

- **Signatures are not verified**, only checksums. Few projects in the registry publish signatures, and those use several different systems.
- **Setup programs finish outside Rustyard.** For MSI, setup `.exe`, PKG, DEB and RPM you complete the installation, and later the removal, in the system's own windows.
- **Rustyard itself is not signed on Windows**, so SmartScreen may warn you the first time you open a downloaded copy. The macOS app is signed with a Developer ID and notarized by Apple since 0.8.1.
- **Not tested automatically:** Macs with Apple silicon, the window itself, and package managers that ask for an administrator password on Linux. CI installs, updates, replaces and removes real applications on Windows, Intel Macs and Linux (x86-64 and ARM) with `cargo xtask e2e` ([`crates/xtask/src/e2e.rs`](../crates/xtask/src/e2e.rs)); `replace` in PowerShell has its own test.
- **Oxidize can miss programs**, such as Microsoft Store apps and ones its [list](../registry/incumbents.toml) does not name.
- **Some logos are missing.** Logos come from GitHub. An app owned by a personal account gets a square PNG found in its repository; one with none shows a letter until its manifest names an `icon`.
