use std::path::Path;

use hoshizora_adapters::adapter_for;
use hoshizora_core::{Index, Packs, build_graph};
use hoshizora_model::{EdgeKind, EntrypointKind, NodeKind};

fn index(sources: &[(&str, &str, &str)]) -> Index {
    let files = sources
        .iter()
        .map(|(path, module, source)| {
            let adapter = adapter_for(Path::new(path)).unwrap();
            adapter.parse(path, source, module).unwrap()
        })
        .collect();
    Index::new(build_graph(Path::new("/repo"), files, &Packs::builtin()))
}

/// Every route with the functions that handle it, sorted.
fn handled(idx: &Index) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = idx
        .graph()
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Route)
        .map(|n| {
            let mut handlers: Vec<String> = idx
                .outgoing(&n.id)
                .into_iter()
                .filter(|e| e.kind == EdgeKind::Handles)
                .map(|e| e.to.trim_start_matches("fn:src/").to_owned())
                .collect();
            handlers.sort();
            (n.name.clone(), handlers)
        })
        .collect();
    out.sort();
    out
}

fn expect(idx: &Index, routes: &[(&str, &[&str])]) {
    let expected: Vec<(String, Vec<String>)> = routes
        .iter()
        .map(|(route, handlers)| {
            (
                (*route).to_owned(),
                handlers.iter().map(|h| (*h).to_owned()).collect(),
            )
        })
        .collect();
    assert_eq!(handled(idx), expected);
}

#[test]
fn each_method_of_a_route_has_its_own_handler() {
    let idx = index(&[(
        "src/items.rs",
        "app::items",
        r#"
use axum::Router;
use axum::routing::get;

pub fn items_router() -> Router {
    Router::new()
        .route("/items", get(list).post(erase(create)).delete(erase(delete)))
        .route(
            "/items/{id}",
            get(one)
                .put(update)
                .patch(update),
        )
        .route("/a", get(one)).route("/b", get(list))
}

fn erase<H>(handler: H) -> H { handler }
async fn list() {}
async fn create() {}
async fn delete() {}
async fn one() {}
async fn update() {}
"#,
    )]);
    expect(
        &idx,
        &[
            ("DELETE /items", &["items.rs#delete"]),
            ("GET /a", &["items.rs#one"]),
            ("GET /b", &["items.rs#list"]),
            ("GET /items", &["items.rs#list"]),
            ("GET /items/{}", &["items.rs#one"]),
            ("PATCH /items/{}", &["items.rs#update"]),
            ("POST /items", &["items.rs#create"]),
            ("PUT /items/{}", &["items.rs#update"]),
        ],
    );
    let delete = idx.node("fn:src/items.rs#delete").unwrap();
    assert_eq!(delete.entrypoint, Some(EntrypointKind::HttpHandler));
}

const CRUD: &str = r#"
use axum::Router;
use axum::routing::get;

pub fn router() -> Router {
    Router::new()
        .route("/", get(list))
        .route("/{id}", get(one))
}

async fn list() {}
async fn one() {}

#[cfg(test)]
mod tests {
    fn mounted() -> axum::Router {
        axum::Router::new().nest("/try", super::router())
    }
}
"#;

#[test]
fn nested_routers_register_their_full_paths() {
    let idx = index(&[
        ("src/a.rs", "app::a", CRUD),
        ("src/b.rs", "app::b", CRUD),
        (
            "src/main.rs",
            "app",
            r#"
use axum::Router;

mod a;
mod b;

fn main() {
    let app = Router::new().nest("/api/a", a::router()).nest("/api/b", b::router());
    serve(app);
}

fn serve(_app: Router) {}
"#,
        ),
        (
            "web/src/api.ts",
            "web/src/api",
            "export async function load(id: string) {\n  return fetch(`/api/a/${id}`);\n}\n",
        ),
    ]);
    expect(
        &idx,
        &[
            ("ANY /try", &[]),
            ("GET /api/a", &["a.rs#list"]),
            ("GET /api/a/{}", &["a.rs#one"]),
            ("GET /api/b", &["b.rs#list"]),
            ("GET /api/b/{}", &["b.rs#one"]),
        ],
    );
    let requested: Vec<&str> = idx
        .outgoing("fn:web/src/api.ts#load")
        .into_iter()
        .filter(|e| e.kind == EdgeKind::Requests)
        .map(|e| e.to.as_str())
        .collect();
    assert_eq!(requested, ["route:GET /api/a/{}"]);
}

#[test]
fn a_prefix_follows_variables_wrappers_merges_and_inner_nests() {
    let idx = index(&[(
        "src/main.rs",
        "app",
        r#"
use axum::Router;
use axum::routing::{get, post};

fn users_router() -> Router {
    Router::new().route("/", get(users)).merge(roles_router())
}

fn roles_router() -> Router {
    Router::new().route("/roles", get(roles))
}

fn limited(router: Router, _per_minute: u32) -> Router {
    router
}

fn api() -> Router {
    let users_routes = users_router().with_state(1);
    Router::new()
        .nest("/users", limited(users_routes, 5))
        .nest("/jobs", Router::new().route("/run", post(run)))
        .nest("/other", vendored::routes())
}

fn main() {
    let native = api();
    let app = Router::new()
        .route("/health", get(health))
        .nest("/api", native);
    let app = app.layer(1);
    serve(app);
}

fn serve(_app: Router) {}
async fn users() {}
async fn roles() {}
async fn run() {}
async fn health() {}
"#,
    )]);
    expect(
        &idx,
        &[
            ("ANY /api/other", &[]),
            ("GET /api/users", &["main.rs#users"]),
            ("GET /api/users/roles", &["main.rs#roles"]),
            ("GET /health", &["main.rs#health"]),
            ("POST /api/jobs/run", &["main.rs#run"]),
        ],
    );
}
