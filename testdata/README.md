# Test fixtures

Real API responses captured 2026-11-26, used by the offline test suite. The
suite maps them through the parsers, ranker and BookOrbit field mapping, so it
keeps passing when the upstreams are down.

| File | Source | Terms |
|---|---|---|
| `openalex_*.json` | `api.openalex.org` | OpenAlex data is CC0; API use per <https://openalex.org/about/terms> |
| `crossref_*.json` | `api.crossref.org` | Retrieved under Crossref's REST API terms, <https://www.crossref.org/documentation/retrieve-metadata/rest-api/> |

They are trimmed publisher metadata records. Abstracts and other textual
fields belong to their publishers and appear here only as test fixtures; they
are not redistributed as a dataset.
