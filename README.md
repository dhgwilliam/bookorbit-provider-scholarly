# scholarly

[![Publish](https://github.com/dhgwilliam/bookorbit-provider-scholarly/actions/workflows/publish.yml/badge.svg)](https://github.com/dhgwilliam/bookorbit-provider-scholarly/actions/workflows/publish.yml)
[![GitHub release](https://img.shields.io/github/v/release/dhgwilliam/bookorbit-provider-scholarly)](https://github.com/dhgwilliam/bookorbit-provider-scholarly/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)

An external metadata provider for [BookOrbit](https://github.com/bookorbit/bookorbit) that
answers metadata searches from the scholarly record: **journal articles, monographs, edited
volumes, book chapters, theses and conference papers**, fetched from
[OpenAlex](https://openalex.org) (primary) and [Crossref](https://www.crossref.org) (canonical
fallback, ISBN lookups).

It exists because BookOrbit's built-in sources (Google Books, Goodreads, …) know nothing about
academic PDFs. Drop `Beyond Project Cybersyn — Mariátegui (2025).pdf` into your library and this
provider finds:

> **Beyond Project Cybersyn: Tracing the Influence of Stafford Beer Projects and Ideas in Latin America**
> José-Carlos Mariátegui · *Systemic Practice and Action Research* 38(2), article 9 · 2025
> DOI `10.1007/s11213-025-09717-2` · CC BY 4.0 — with the full abstract, keywords, and a generated cover.

## Related work and prior art

- [BookOrbit's official metadata-provider directory](https://github.com/bookorbit/bookorbit-metadata-providers) —
  the ready-made retail, regional, manga and audiobook providers this follows.
- [The book-metadata-provider OpenAPI spec](https://github.com/FlyinPancake/book-metadata-provider) —
  the shared contract, based on Audiobookshelf's custom-provider API.
- [Audiobookshelf community providers](https://audiobookshelf.org/docs/documentation/community/community-providers/) —
  providers built on that same spec.
- [orbitr](https://pypi.org/project/orbitr/) — a terminal literature-search CLI for arXiv,
  Semantic Scholar and Zotero (not a BookOrbit provider; its DOI/title dedupe approach was
  an inspiration here).

As of November 2026, neither BookOrbit's directory nor Audiobookshelf's community list had an
academic / Crossref / OpenAlex metadata provider, and a repository search found none. This is a
focused adapter for the scholarly record, not a replacement for the general book sources above.

## How it works

A provider is a small stateless HTTP service that sits next to BookOrbit on the same Docker
network. BookOrbit calls it over HTTP — it never runs provider code. Three endpoints:

- `GET /provider/info` — identity, capabilities, icon.
- `GET /search?query=&author=&isbn=&mediaType=&limit=` — matches, best first.
- `GET /book/{id}` — one record by the id we issued earlier, or `404`.

Plus `/cover/{id}.png`, `/icon.png` and `/healthz`, which are public (they carry only public
metadata) even when `AUTH_TOKEN` is set.

Routing inside `search`:

| Input | Path |
|---|---|
| Query contains a DOI | OpenAlex by DOI, Crossref fallback |
| `isbn` param present | Crossref `filter=isbn:`, ranked against the title |
| Title (+ author) | OpenAlex search, ranked locally; Crossref fallback on failure |
| `mediaType=audiobook` | empty (we only carry print) |

**Precision over recall.** BookOrbit's field rules are global and it remembers empty answers, so
a wrong result is worse than no result. The local ranker drops anything below the bar:
title similarity ≥ 0.80 against the query (exact, substring, or sliding-window partial match),
reject outright when a named author doesn't match, and refuse one- or two-word queries that
aren't pinned down by an author. Citation count breaks ties.

## Configuration

| Env | Default | Meaning |
|---|---|---|
| `PORT` | `8080` | Listen port |
| `PUBLIC_BASE_URL` | `http://localhost:8080` | Base for `avatarUrl` and cover URLs; set to the address BookOrbit uses, e.g. `http://scholarly:8080` |
| `OPENALEX_API_KEY` | none | Free key from openalex.org: 10 → 30 req/s and a real daily budget |
| `CROSSREF_MAILTO` | none | Your address for Crossref's polite pool; strongly recommended |
| `AUTH_TOKEN` | none | If set, `/search` and `/book` require this exact `Authorization` header |
| `COVERS` | `on` | `off` disables generated covers |
| `GENRES` | `keywords` | `keywords` (OpenAlex keywords, max 6) or `off` |
| `SERIES_MODE` | `off` | `journal` adds journal-name + volume as the series for articles; `all` also adds the containing book for chapters |

`version` in `/provider/info` is the crate version; BookOrbit caches answers per version, so bump
it whenever the mapping changes. The `key` (`scholarly`) is permanent — never change it.

## Run it

```bash
cargo run --release            # serve on :8080
scholarly healthcheck          # Docker health probe (works in scratch: no shell)
docker build -t scholarly .
docker run --rm -p 8080:8080 -e CROSSREF_MAILTO=you@example.org scholarly
```

Prebuilt multi-arch images (amd64 + arm64) are published to
`ghcr.io/dhgwilliam/scholarly-provider` when a `v*` tag is pushed:

```bash
docker run --rm -p 8080:8080 ghcr.io/dhgwilliam/scholarly-provider:0.1.1
```

Or beside BookOrbit, same compose network, no published port:

```yaml
services:
  scholarly:
    image: scholarly:0.1.0
    restart: unless-stopped
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    environment:
      PUBLIC_BASE_URL: http://scholarly:8080
      OPENALEX_API_KEY: ${OPENALEX_API_KEY:-}
      CROSSREF_MAILTO: you@example.org
    deploy:
      resources:
        limits:
          memory: 134217728
    healthcheck:
      test: ["CMD", "/scholarly", "healthcheck"]
      interval: 30s
      timeout: 5s
      retries: 3
```

Then in BookOrbit: **Settings → Metadata → Providers → External providers → Add provider**,
address `http://scholarly:8080`, *Allow private address* on, **Test**, turn it on. Add it to your
field rules (bottom of the list is safest for `title`; `description` and `authors` can go first
if your library is mostly academic). You may need an OpenAlex API key for a large library
refresh: search calls are metered, and the free key buys about 1,000 searches a day.

## Limits, failures, caching

- OpenAlex: ≤ 4 concurrent requests; a 429 is retried once, then surfaced to BookOrbit as
  `429 + Retry-After` so it backs off. Keyless: 10 req/s. With key: 30 req/s.
- Crossref: serialised at 1 req/s (it throttles bursts); same 429 semantics.
- An upstream failure is a `502`, never an empty list — to BookOrbit an empty list means "this
  book is not there", and it remembers that.
- In-memory caches: search results 6 h, lookups and covers 24 h. Stateless, no volume, no
  database.

## Privacy

BookOrbit sends the provider each book's **title, author and ISBN**, and nothing else about your
library. The provider forwards those to OpenAlex and Crossref — that's what it means to search
them. Logs record request paths, statuses and timings, never the queries themselves. Set
`AUTH_TOKEN` if you expose the provider beyond your own network.

Abstracts and keywords come from OpenAlex and Crossref under their API terms, for display in
your personal library; don't republish them as a dataset. No publisher pages are scraped, and
there is no Google Scholar path (it has no API and forbids scraping).

## Development

```bash
cargo test                      # unit + API tests against saved fixtures, offline
go run <path-to-bookorbit-metadata-providers>/conformance -url http://localhost:8085 -query "Beyond Project Cybersyn"
```

`testdata/` holds real API responses, captured for the flagship record and its search results.
Golden tests map them through the parser, ranker and BookOrbit field mapping, so the suite
passes when the upstreams are down.

### Verified acceptance (live)

- `search?query=Beyond Project Cybersyn&author=Mariátegui` → the paper, first, full metadata.
- `search?query=10.1007/s11213-025-09717-2` → the paper (DOI pasted into the box).
- `search?query=Beyond Project Cybersyn - Mariategui (2025).pdf` → the paper (filename style).
- `search?query=definitely not a paper` → `{"matches":[]}` (no false positives).
- `search?isbn=978-0-226-45812-0` → Kuhn, *The Structure of Scientific Revolutions*, U. Chicago Press.
- BookOrbit conformance checker: **0 failures, 0 warnings**.

## License

MIT — see [LICENSE](LICENSE). Bundled DejaVu fonts: Bitstream Vera license plus
public-domain additions, see [assets/LICENSE.dejavu](assets/LICENSE.dejavu).
Test fixtures in `testdata/` are OpenAlex (CC0) and Crossref API responses;
see [testdata/README.md](testdata/README.md).

## Getting listed in BookOrbit's provider directory

BookOrbit's ready-made provider list reads from
[`bookorbit-metadata-providers`](https://github.com/bookorbit/bookorbit-metadata-providers).
To be offered under *Available to install* in every instance, open a PR there
that adds a `directory.json` entry pointing at the GHCR image. Read BookOrbit's
[AI usage policy](https://github.com/bookorbit/bookorbit/blob/main/docs/AI_POLICY.md)
first: AI-assisted contributions must be disclosed in the PR description, and
images must be human-created or properly licensed (the icon and generated
covers here are deterministic typography from public metadata, not AI output).
The provider itself runs anywhere as a sidecar regardless of the directory.
