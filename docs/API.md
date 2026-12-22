# REST API and data files

Rustyard's catalog is open to scripts and agents in two forms: a search API, and the whole registry as static JSON files. Neither needs a key or an account, and both allow any origin.

- [REST API](#rest-api)
- [Data files](#data-files)
- [Features](#features)

## REST API

A public, read-only JSON API at `https://api.rustyard.store`. CORS is open to any origin and queries are not logged. Answers are cached for up to five minutes. It runs the same search code as the `rustyard` CLI, so results rank the same.

| Endpoint | Returns |
|---|---|
| `GET /v1/search?q=&os=&category=&limit=` | Apps ranked by relevance. With several words, apps that match more of them come first. `os` (`windows`, `macos`, `linux`) ranks apps for that system first, `limit` is 1–100. These filter: `category`, `os_only=true` (only apps for `os`), `gui` (`true` for desktop apps, `false` for everything without a window), `kind` (`application`, `library`, `framework`) and `license` (`permissive`, `copyleft`). To [search by feature](#search-by-feature): `need`, `without` and `include_unknown`. |
| `GET /v1/apps/{id}` | One app with its release files, SHA-256 digests, [install checks](HOW-IT-WORKS.md#install-checks) and where each of its [features](#features) comes from. |
| `GET /v1/alternatives/{program}` | A program, by id, name or alias, with its Rust alternatives. |
| `GET /v1/features?category=` | The [features](#features) apps can have, or only those for one category. |
| `GET /v1/resolve?q=` | How search [reads words as features](#read-words-as-features), without searching. `text` works in place of `q`. |
| `GET /v1/compare?apps=&features=` | 2 to 8 apps [side by side](#compare-apps) on features. |
| `POST /mcp` | The [remote MCP server](MCP.md#remote-mcp-server). |

```console
$ curl -s 'https://api.rustyard.store/v1/search?q=vscode&limit=2'
{"items":[{"id":"zed","name":"Zed","alternative_to":{"name":"VS Code","relation":"partial"},
  "latest_version":"v1.33.0","install":"rustyard install zed", ...},
  {"id":"lapce","name":"Lapce","alternative_to":{"name":"VS Code","relation":"partial"}, ...}]}
```

The contract is [`openapi.json`](https://rustyard.store/api/v1/openapi.json) (OpenAPI 3.1). Errors are JSON (`{"error": "..."}`). The limit is 60 requests a minute per IP address.

The API is a Cloudflare Worker written in Rust and compiled to WebAssembly. [`worker/README.md`](../worker/README.md) covers how it is built, run and deployed.

## Data files

The whole [registry](REGISTRY.md) is published as JSON on rustyard.store and rebuilt after every change. No rate limit.

| File | Contents |
|---|---|
| [`/api/v1/apps.json`](https://rustyard.store/api/v1/apps.json) | Every application |
| `/api/v1/apps/{id}.json` | One application with its release files, SHA-256 digests and compatibility tests (`tested`) |
| [`/api/v1/incumbents.json`](https://rustyard.store/api/v1/incumbents.json) | Programs that have a Rust alternative, such as VS Code, grep and Postman |
| [`/api/v1/categories.json`](https://rustyard.store/api/v1/categories.json) | Categories and app counts |
| [`/api/v1/features.json`](https://rustyard.store/api/v1/features.json) | [Features](#features) apps can have, with how many apps are known to have each |
| [`/api/v1/index.json`](https://rustyard.store/api/v1/index.json) | The registry index Rustyard itself reads |
| [`/badge/apps.json`](https://rustyard.store/badge/apps.json) | The number of apps, as a [shields.io endpoint](https://shields.io/badges/endpoint-badge) |
| [`/badge.svg`](https://rustyard.store/badge.svg) | The **Listed on Rustyard** badge for app READMEs |
| [`/api/v1/openapi.json`](https://rustyard.store/api/v1/openapi.json) | OpenAPI description of the files and the API |

Records carry `"schema": 1`. Within a schema version, fields are only added, never renamed or removed. The CLI gives the same records: add `--json` to `rustyard search`, `info`, `list`, `features` or `compare`. More at [rustyard.store/agents](https://rustyard.store/agents/).

## Features

Every app record has `features`: what the app is known to have or lack, such as GPU rendering, each with a `state` of `yes`, `partial`, `plugin` (with a plugin for the app), `planned` or `no`, and the systems it holds on in `os` (empty means all). A feature that is not listed is unknown: no claim yet, not missing. `keywords` lists other words the app is found by.

```json
"features": [{ "id": "gpu-rendering", "name": "GPU rendering", "state": "yes", "os": [] }]
```

One app (`/v1/apps/{id}` or `/api/v1/apps/{id}.json`) also has `feature_evidence`, one entry per claim: its `source` (`extracted` for words read from the project's pages, `author`, `upstream` or `maintainer`), the `url` of the project's page that says so, the `quote` from that page, and `checked`, the day a person opened the page and agreed. `checked` is `null` while the claim is not checked by a person yet. Show a quote as the project's words, with its link. How claims are added is in [CONTRIBUTING.md](../CONTRIBUTING.md#say-what-an-app-can-do).

`/v1/features` lists every feature with its `id`, `name`, `aliases`, the categories it `applies_to` (empty means all), its `description` and `apps`, how many apps are known to have it. Without `category` it is the same list as `features.json`. With one of `data`, `development`, `games`, `productivity`, `server`, `social`, `system` or `terminal`, it lists only the features for that category.

Search turns words into features by matching them against the feature names and aliases, with no AI model or other service involved. The rules are in [How Rustyard works](HOW-IT-WORKS.md#search).

### Search by feature

Words in `q` that name a feature, by its id, name or an alias ("gpu", "vi mode", "split panes"), rank apps known to have it higher and apps known to lack it, or only planning it, lower. Words that ask to leave a feature out ("terminal without ai") rank apps known to have it lower. Words leave no app out. To require or exclude features, name them in these parameters:

| Parameter | What it does |
|---|---|
| `need` | Keeps only apps known to have every feature named, at least in part. Apps that have them all fully come first, then those that have some only in part or with a plugin. `q` may be left out; the apps then come in the order of an empty search. |
| `without` | Leaves out apps known to have the feature. Apps with no claim yet for it stay. |
| `include_unknown` | `true` also lists apps with no claim yet for a needed feature, after the others. |

`need` and `without` take ids, names or aliases, comma separated, repeated or both, at most 10 each and 200 characters each. An app with no claim yet for a needed feature is unknown, not missing: it is left out by default and never counted as lacking it. A name that is not a feature gives a 400 with the closest ids, starting with the parameter: ``need: unknown feature `gpu-rendring` (closest: gpu-rendering)``. Naming one feature in both gives a 400: `` `gpu-rendering` cannot be both needed and left out ``.

The response adds `features`, what the search understood:

| Field | What it holds |
|---|---|
| `read` | Features the words in `q` name. Apps known to have them rank higher and apps known to lack them lower; none is required. |
| `read_without` | Features the words ask to leave out ("terminal without ai"). Apps known to have them rank lower; none is left out. |
| `need` | Features the search requires. Apps known to have every one come first; apps with no claim yet for one are kept only with `include_unknown`. |
| `without` | Features no app found is known to have. |
| `include_unknown` | Whether apps with no claim yet for a needed feature were kept. |
| `unknown_left_out` | The number of apps left out only because no claim says whether they have a needed feature. It counts only apps that pass the other filters, `category` included. |

`read`, `read_without`, `need` and `without` hold `{id, name}`. When the words or `need` name a feature, each item has `coverage`: the ids of the features asked for, each in one of `has`, `partly` (in part or with a plugin), `lacks` (known not to have it), `planned` (does not have it yet but plans to) and `unknown` (no claim yet). Otherwise `coverage` is `null`.

```console
$ curl -s 'https://api.rustyard.store/v1/search?q=editor&need=vi%20mode&limit=2'
{"items":[{"id":"zed","name":"Zed", ...,
   "coverage":{"has":["vim-keybindings"],"partly":[],"lacks":[],"planned":[],"unknown":[]}},
  {"id":"warp", ...}],
 "features":{"read":[],"read_without":[],"need":[{"id":"vim-keybindings","name":"Vim keybindings"}],
   "without":[],"include_unknown":false,"unknown_left_out":21}, ...}
```

### Read words as features

`/v1/resolve?q=` reads words the way search does, without searching: the features they name, those they ask to leave out, and the other words. Use it to show a user what their words were taken to mean before searching with `need`. `text` is another name for `q`. It is at most 200 characters, and an empty one gives empty lists. A query that is exactly a program's name ("visual studio code", "grep") names no features.

```console
$ curl -s 'https://api.rustyard.store/v1/resolve?q=terminal%20with%20gpu%20rendering%20and%20vi%20mode%20without%20ai'
{"features":[{"id":"gpu-rendering","name":"GPU rendering","words":"gpu rendering"},
   {"id":"vim-keybindings","name":"Vim keybindings","words":"vi mode"}],
 "without":[{"id":"ai-assistant","name":"AI assistant","words":"ai"}],
 "other_words":["terminal"]}
```

### Compare apps

`/v1/compare?apps=zed,helix&features=vi%20mode` puts 2 to 8 apps, by id, side by side. `features` takes up to 30 ids, names or aliases; without it, every feature any of the apps has a claim for is compared. Each feature has one cell per app, in the order of `apps`, with its `state`, the systems it holds on in `os`, and its `evidence` in the same form as `feature_evidence`. A `null` state means unknown: no claim yet, which is not the same as `no`. A claim's `evidence.checked` is `null` until a person has checked it. An app id Rustyard does not know gives a 404 that names it.

```json
{"apps":[{"id":"zed","name":"Zed","page":"https://rustyard.store/apps/zed/"}, ...],
 "features":[{"id":"vim-keybindings","name":"Vim keybindings","cells":[
   {"app":"zed","state":"yes","os":[],"evidence":{"source":"extracted","quote":"Zed includes a Vim emulation layer.","checked":null, ...}},
   {"app":"helix","state":"partial","os":[], ...}]}]}
```
