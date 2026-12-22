# Serving projects and traces

How to run `hoshizora serve` for more than one local graph: several repositories, projects
declared at startup, following a remote, reclaiming disk, and routing OpenTelemetry spans. The
endpoints are listed in [api.md](api.md).

## Add repositories by URL

One server can hold several projects. Give it a data dir and add repositories by URL; each is
shallow-cloned and indexed in the background, and the list survives restarts:

```sh
hoshizora serve --data-dir .hoshizora
curl -X POST localhost:7317/api/projects -H 'content-type: application/json' \
     -d '{"url":"https://github.com/tokio-rs/mini-redis","services":["mini-redis"]}'
curl localhost:7317/api/projects                           # poll until status is "ready"
curl localhost:7317/api/projects/tokio-rs-mini-redis/search?q=set
```

Every `/api/...` route also exists under `/api/projects/{id}/...`; the unprefixed form is the
first project. Set `HOSHIZORA_GIT_TOKEN` to clone private GitHub repositories.

## Declare projects at startup

Projects can also be declared on the command line, so a server whose data dir is wiped (a
container without a volume) re-creates them on every start without blocking startup:

```sh
hoshizora serve --project https://github.com/tokio-rs/mini-redis@master \
                --project 'docs=./site'                    # [name=]<url>[@ref] or [name=]<path>
hoshizora serve --projects-file projects.json             # [{"url":..,"ref":..,"name":..,"services":[..]}, {"path":..}]
HOSHIZORA_PROJECTS=https://github.com/a/b,https://github.com/c/d hoshizora serve
```

A declared URL or path that is already registered keeps its clone and graph; its declared
`name`, `services` and `ref` are merged in on every start (a changed `ref` queues a rebuild), so
the flags are safe to keep when the data dir does persist.

## Follow a remote

Auto-refresh is opt-in per project: tick it on the project card, or `PATCH /api/projects/{id}`
with `{"auto_refresh": true}`; it is saved in `projects.json`. For opted-in projects, every
`--refresh-interval` minutes (`HOSHIZORA_REFRESH_INTERVAL`, default 15, 0 disables) a
`git ls-remote` compares the tracked ref with the indexed commit and rebuilds when it moved;
rebuilds run one project at a time.

Clones, fetches and `ls-remote` calls that fail on a network error (DNS, refused or reset
connection, TLS, HTTP 5xx) are tried 4 times with a 1s, 2s, 4s backoff; authentication and
not-found errors fail at once. A git project still left `failed` by a network error is rebuilt at
the next `--refresh-interval` tick, opted in or not.

A project without a declared `ref` also follows the deployed code: when its spans carry a
`service.version` and the remote has a tag `v<version>` or `<version>`, the project switches to
that tag. When several deployments report different versions, the newest by semver among those
seen in the last 24 hours is followed (a pre-release sorts below its release), so a rollback is
followed once the newer version stops reporting. The 16 versions seen last are kept; a value over
64 bytes or that is not a version number is ignored. `GET /api/projects` shows the declared `ref`,
the `tracked_ref` adopted this way, the `indexed_ref`/`commit` the graph was built from, the
followed `seen_version` and the `recent_versions` it was picked from, so a stale graph is visible.

## Limits

A project that breaks a limit ends as `failed` with the reason in `error`, and its unfinished
clone is deleted. 0 disables a limit.

| Option | Env | Default | Limit |
|---|---|---|---|
| `--max-repo-bytes` | `HOSHIZORA_MAX_REPO_BYTES` | `400000000` | Size of one clone, `.git` included |
| `--min-free-bytes` | `HOSHIZORA_MIN_FREE_BYTES` | `100000000` | Free space kept on the data disk |
| `--max-files` | `HOSHIZORA_MAX_FILES` | `50000` | Source files in one project |
| `--index-timeout` | `HOSHIZORA_INDEX_TIMEOUT` | `600` | Seconds one index run may take |

## Reclaim disk

Clones are only needed while indexing and for the source panel, so on a small volume they can be
purged without losing anything: the project stays registered and its graph keeps being served,
and the next reindex clones again. Path projects are never touched.

```sh
curl localhost:7317/api/storage                                    # clone/graph bytes per project, disk free
curl -X POST localhost:7317/api/projects/tokio-rs-mini-redis/purge # {"id":..,"freed_bytes":..}
curl -X POST localhost:7317/api/purge                              # every idle git project
```

The viewer's home screen shows the same sizes with "Purge clone" and "Purge all clones" buttons.

## Feedback panel

`--feedback-endpoint <url>` (`HOSHIZORA_FEEDBACK_ENDPOINT`) turns on the viewer's feedback panel
([`@dorsk/hmm`](https://www.npmjs.com/package/@dorsk/hmm)): reports, with the server and viewer
versions, are sent to `<url>/v1/reports`. Unset, the panel is off.

## Send spans

hoshizora listens for OTLP/HTTP on its own port and on the standard port 4318, so stock SDKs
need no configuration. Port 4318 accepts `POST /v1/traces` and nothing else; the API and the
viewer stay on the main port. To point SDKs at the main port:

```sh
OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:7317
OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf
```

Spans join to code through `code.function.name`, `code.file.path` + `code.line.number`
(Rust `#[tracing::instrument]` emits these through `tracing-opentelemetry`), `http.route`,
`db.collection.name` / `db.query.text`, `messaging.destination.name` and server addresses.

In the viewer, **Live** shows spans as they arrive and **Heat** colours functions by self time,
call rate or p95.

With several projects, spans are routed to the project owning their `service.name`, else by the
`x-hoshizora-project` header or `?project=` (an id or a name), else by where their `code.filepath` resolves.
