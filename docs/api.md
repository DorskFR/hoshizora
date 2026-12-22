# HTTP API

Served by `hoshizora serve` on `127.0.0.1:7317`. The standard OTLP/HTTP port `4318` (when free)
serves only `POST /v1/traces`, so stock SDKs export to it with no configuration. All bodies are
JSON; types live in `crates/hoshizora-model`.

Web pages of other origins can only post spans: `/v1/traces` answers CORS requests from any
origin, no other route does. A `POST`, `PATCH` or `DELETE` that a browser marks as coming from
another origin (`Sec-Fetch-Site`, else `Origin` against `Host`) gets `403`; clients that send
neither header, such as `curl`, are not affected.

## Server

| Endpoint | Response |
|---|---|
| `GET /healthz` | `200 {"status": "ok"}` |
| `GET /version` | `{"version": "x.y.z"}`, the server version |
| `GET /api/config` | `{"feedback_endpoint": string \| null}`, read by the viewer |

## Projects

One server holds several projects. Every `/api/...` endpoint below is also served under
`/api/projects/{project}/...`; the unprefixed form targets the first registered project
(`404` when none is registered). Requests to a project that is still `cloning`/`indexing`
or has `failed` get `409 {"error", "status"}`. Errors are JSON `{"error": "..."}`.

| Method | Path | Response |
| --- | --- | --- |
| GET | `/api/projects` | `Project[]` |
| POST | `/api/projects` | body `AddProject` (`{url, ref?, name?, services?}`) → `202 Project`. Shallow-clones the git URL into the data dir and indexes it in the background; poll until `status` is `ready` or `failed`. Adding a URL that is already registered returns the existing project. |
| GET | `/api/projects/{project}` | `Project` |
| POST | `/api/projects/{project}/reindex` | `202 Project`: fetch the latest commit and rebuild; `409` while a rebuild is already running |
| DELETE | `/api/projects/{project}` | `204`, removes the clone, the graph and the saved runtime stats; `409` while cloning or indexing |
| POST | `/api/projects/{project}/purge` | `Purged` (`{id, freed_bytes}`): deletes the clone of a git project to reclaim disk; the project stays `ready` and its graph keeps being served, `/api/source` answers `410` until a `reindex` clones again. `400` for a path project (local trees are never deleted), `409` while cloning or indexing |
| POST | `/api/purge` | `PurgeReport` (`{projects: Purged[], freed_bytes}`): purges every idle git project |
| GET | `/api/storage` | `Storage`: `projects: [{id, clone_bytes, graph_bytes}]` (`clone_bytes` is `null` without a clone), `clone_bytes` and `graph_bytes` totals, and `disk: {total_bytes, free_bytes}` of the data dir's filesystem (`null` off Unix). Walks the clones on each call; `GET /api/projects` never does |

`id` is `owner-repo` of the URL, lowercased (`dorskfr-hoshizora`); only `https://`, `ssh://`
and `git@host:path` URLs are accepted. `ref` may be a branch or tag.

Private GitHub repositories are cloned with `HOSHIZORA_GIT_TOKEN` when set. The project list
persists in `<data-dir>/projects.json` and is restored on start (a file that does not parse is
kept as `projects.json.corrupt-<unix time>` and the list starts empty); a graph built by another
hoshizora version (`meta.indexer`) is served as is and rebuilt in the background. Projects declared with
`serve --project [name=]<url>[@ref]` (repeatable; also comma-separated in `HOSHIZORA_PROJECTS`)
or `--projects-file <json>` (`HOSHIZORA_PROJECTS_FILE`; an array of `AddProject` bodies or
`{path, name?}` entries) are added on start when their URL or path is not registered yet, and
clone and index in the background like a `POST`. Refs containing `/` need the file form.

Spans go to the project whose `services` contains the resource's `service.name`; otherwise to
the project whose id or name is in the `x-hoshizora-project` header or `?project=` on
`/v1/traces` (`404` when there is none, after the other spans were stored); otherwise
to the project their `code.filepath` resolves in; otherwise to the only project. With several
projects, spans none of them claims are dropped. Spans of a project that is not `ready` are
dropped and counted in `partial_success` of the `200` answer. Each project
has its own runtime stats, traces, insights and `runtime/stream`.

## Graph

| Method | Path | Response |
| --- | --- | --- |
| GET | `/api/graph?detail=full\|slim` | `Graph`. `slim` (for the viewer) keeps the same shape but empties `function.doc/signature/params/attributes`, `function.complexity.basis` and edge `attrs` other than `candidates`, and drops `contains`, `imports` and `uses` edges (rebuild hierarchy from `node.parent`). Both are serialised once per process; all `/api` responses are gzip/br compressed when `Accept-Encoding` allows. |
| GET | `/api/nodes/{id}` | `NodeDetail` (id URL-encoded) |
| GET | `/api/source?file=&start=&end=` | `Source` |
| GET | `/api/search?q=&limit=` | `SearchHit[]` |
| GET | `/api/entrypoints` | `Node[]` with `entrypoint` set |

## Queries

| Method | Path | Response |
| --- | --- | --- |
| GET | `/api/flow?from={id}&depth=&kinds=calls,spawns,requests,handles,reads,writes,publishes` | `Subgraph`: everything `from` triggers |
| GET | `/api/impact?of={id}&depth=` | `Impact`: everything that reaches `of` |
| GET | `/api/story?from={id}&depth=` | `Story`: the flow condensed for humans — steps grouped into lanes (UI, services, databases, externals), pure helpers folded into their caller, tests and name-heuristic edges left out, at most 60 steps |
| GET | `/api/dead` | `Node[]` with `dead = true` |
| GET | `/api/effects?kind=db_write&target=sessions` | `Node[]` with that direct effect. Kinds: `network`, `db_read`, `db_write`, `db_delete` (`DELETE FROM`, ORM delete/remove), `fs_read`, `fs_write`, `process`, `spawn`, `join`, `lock` (also transaction begins and `SELECT ... FOR UPDATE`), `publish`, `subscribe`, `sleep`, `blocking` |
| GET | `/api/insights` | `Insights`: static + runtime findings. Static kinds: `io_in_loop` (network or database work per iteration, directly or through a callee; spawned work is not counted), `parallelisable` (consecutive independent awaits, all network or database, not already arguments of one `join!`/`try_join!`/`select!`, not two writes, none touching a table an earlier one writes), `inefficient` only with `?inefficient=true` (blocking calls in async code, not counting spawned work; loops nested three deep, a loop nested in a loop over the same collection, branching recursion; loops over constants, a part of the enclosing item or a lookup keyed by it, a window around a point, or stopping at a constant cap add no depth, and recursion into parts of the input is a tree walk), `read_then_write` (a table read, then written later in the same function across an await, with no lock or transaction before the write, where the write passes on a value bound since the read or sits in a branch, after the read, that tests such a value (check, then act); `ON CONFLICT` / `NOT EXISTS` writes are not reported; deletes are not reported; reads and writes one callee away count at the line of the call), and `unhandled_values` only with `?unhandled_values=true`. `inefficient.self_p95_nanos` is `null` until runtime spans cover the node; such entries sort after the ones with runtime evidence. Without the flag, `inefficient` is still reported for nodes whose runtime self p95 is high and whose code is complex. Test code is skipped unless `?include_tests=true`; `never_observed` is only reported for route handlers and jobs |
| GET | `/api/states?domain=` | `StatesReport`: value domains (enums, literal unions, `as const` lists, typed const blocks) with the branch sites linked to each — per site the function, line, subject, handled and missing values and what the catch-all does (`none`, `throws`, `returns_empty`, `other`) — plus `columns`: every `table.column` SQL outside tests sets to a quoted literal (`SET status = 'done'`, `INSERT ... VALUES (.., 'queued')`), with the writers per value, the statements comparing the column against literals (`readers`) and the ids of domains whose members cover every value written. `domain` filters domains by name or id and columns by `table`, `table.column` or linked domain |

## Runtime

| Method | Path | Response |
| --- | --- | --- |
| POST | `/v1/traces` | OTLP/HTTP trace export, `application/x-protobuf` or `application/json` |
| GET | `/api/runtime/stats` | `NodeStats[]` |
| GET | `/api/runtime/traces?limit=` | recent traces: `{ trace_id, root, spans: RuntimeSpan[] }[]` |
| GET | `/api/runtime/traces/{trace_id}` | one trace, spans joined to nodes |
| GET | `/api/runtime/stream` | SSE, one `LiveEvent` JSON per `data:` line |

Stock SDKs default to `http://localhost:4318`; otherwise set
`OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:7317` and `OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf`.
