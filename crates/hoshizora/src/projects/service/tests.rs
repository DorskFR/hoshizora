use hoshizora_runtime::atomic::write_atomic;

use super::*;
use crate::projects::data::*;
use crate::projects::resource::load_specs_file;

fn unique() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
}

fn git_spec(url: &str, r#ref: Option<&str>, name: Option<&str>) -> ProjectSpec {
    ProjectSpec::Git(AddProject {
        url: url.into(),
        r#ref: r#ref.map(Into::into),
        name: name.map(Into::into),
        services: Vec::new(),
    })
}

#[test]
fn specs() {
    assert_eq!(
        parse_spec("https://github.com/a/b").unwrap(),
        git_spec("https://github.com/a/b", None, None)
    );
    assert_eq!(
        parse_spec("https://github.com/a/b@v1.2").unwrap(),
        git_spec("https://github.com/a/b", Some("v1.2"), None)
    );
    assert_eq!(
        parse_spec("mini-redis=https://github.com/tokio-rs/mini-redis@master").unwrap(),
        git_spec(
            "https://github.com/tokio-rs/mini-redis",
            Some("master"),
            Some("mini-redis")
        )
    );
    assert_eq!(
        parse_spec("git@github.com:a/b.git").unwrap(),
        git_spec("git@github.com:a/b.git", None, None)
    );
    assert_eq!(
        parse_spec("ssh://git@host/a/b@main").unwrap(),
        git_spec("ssh://git@host/a/b", Some("main"), None)
    );
    assert_eq!(
        parse_spec("docs=./src").unwrap(),
        ProjectSpec::Path {
            path: "./src".into(),
            name: Some("docs".into())
        }
    );
    assert_eq!(
        parse_spec("/tmp/repo").unwrap(),
        ProjectSpec::Path {
            path: "/tmp/repo".into(),
            name: None
        }
    );
    assert!(parse_spec("").is_err());
    assert!(parse_spec("https://github.com/a/b@--bad").is_err());
}

#[test]
fn specs_file() {
    let dir = std::env::temp_dir().join(format!("hoshizora-specs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("projects.json");
    std::fs::write(
        &file,
        r#"[{"url":"https://github.com/a/b","ref":"main","services":["b"]},{"path":"/tmp/x","name":"x"}]"#,
    )
    .unwrap();
    let specs = load_specs_file(&file).unwrap();
    assert_eq!(specs.len(), 2);
    assert!(
        matches!(&specs[0], ProjectSpec::Git(a) if a.services == ["b"] && a.r#ref.as_deref() == Some("main"))
    );
    assert!(matches!(&specs[1], ProjectSpec::Path { name: Some(n), .. } if n == "x"));
    std::fs::write(&file, r#"[{"name":"nothing"}]"#).unwrap();
    assert!(load_specs_file(&file).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn configured_projects_are_registered_once_and_indexed() {
    let dir = std::env::temp_dir().join(format!(
        "hoshizora-configured-{}-{}",
        std::process::id(),
        unique()
    ));
    let work = dir.join("work");
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::write(work.join("src/lib.rs"), "pub fn alpha() {}\n").unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&work)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "one"]);

    let indexer = in_process(|root| crate::build_graph(root, None, None));
    let make_state = || {
        AppState::<crate::graph::GraphIndex>::new(
            dir.join("data"),
            Arc::clone(&indexer),
            RuntimeConfig::default(),
            GitOptions {
                allow_file_urls: true,
                timeout: Some(std::time::Duration::from_secs(60)),
                ..Default::default()
            },
            fake_clock(),
        )
    };
    let url = format!("file://{}", work.display());
    let specs = vec![
        parse_spec(&format!("example={url}@main")).unwrap(),
        ProjectSpec::Path {
            path: work.clone(),
            name: None,
        },
    ];

    let state = make_state();
    for spec in specs.clone() {
        state.register(spec).unwrap();
    }
    for spec in specs.clone() {
        state.register(spec).unwrap();
    }
    let listed = state.list();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert_eq!(listed[0].name, "example");
    let opts = GitOptions {
        allow_file_urls: true,
        ..Default::default()
    };
    let remote_main = git::ls_remote(&opts, &url, "main").await.unwrap();
    assert_eq!(
        remote_main,
        git::ls_remote(&opts, &url, "HEAD").await.unwrap()
    );
    assert!(remote_main.is_some_and(|sha| sha.len() == 40));
    assert_eq!(git::ls_remote(&opts, &url, "nope").await.unwrap(), None);
    assert!(matches!(&listed[0].source, ProjectSource::Git { r#ref: Some(r), .. } if r == "main"));
    settle(&state).await;
    for p in state.list() {
        assert_eq!(p.status, ProjectStatus::Ready, "{:?}", p.error);
        assert!(p.nodes > 0);
    }

    let restarted = make_state();
    assert_eq!(restarted.restore().unwrap(), 2);
    assert!(
        restarted
            .list()
            .iter()
            .all(|p| p.status == ProjectStatus::Ready),
        "same-version graphs are not rebuilt"
    );
    for spec in specs {
        restarted.register(spec).unwrap();
    }
    assert_eq!(restarted.list().len(), 2);

    let ids: Vec<String> = restarted.list().into_iter().map(|p| p.id).collect();
    for id in &ids {
        let path = restarted.graph_path(id);
        let mut graph = hoshizora_core::load(&path).unwrap();
        assert_eq!(graph.meta.indexer, hoshizora_core::INDEXER_VERSION);
        graph.meta.indexer = "0.0.0".into();
        std::fs::write(&path, serde_json::to_vec(&graph).unwrap()).unwrap();
    }
    let upgraded = make_state();
    assert_eq!(upgraded.restore().unwrap(), 2);
    assert!(
        upgraded
            .list()
            .iter()
            .all(|p| p.status != ProjectStatus::Ready),
        "graphs from another version are rebuilt"
    );
    assert!(upgraded.get(&ids[0]).is_some());
    settle(&upgraded).await;
    for id in &ids {
        let graph = hoshizora_core::load(&upgraded.graph_path(id)).unwrap();
        assert_eq!(graph.meta.indexer, hoshizora_core::INDEXER_VERSION);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

struct FakeRemote {
    refs: std::sync::Mutex<std::collections::HashMap<String, String>>,
    calls: std::sync::atomic::AtomicUsize,
}

impl FakeRemote {
    fn new(refs: &[(&str, &str)]) -> Arc<Self> {
        Arc::new(Self {
            refs: std::sync::Mutex::new(
                refs.iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            ),
            calls: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    fn set(&self, r#ref: &str, commit: &str) {
        self.refs
            .lock()
            .unwrap()
            .insert(r#ref.into(), commit.into());
    }

    fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Remote for FakeRemote {
    fn ls_remote<'a>(
        &'a self,
        _git: &'a GitOptions,
        _url: &'a str,
        r#ref: &'a str,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Option<String>>> + Send + 'a>> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let found = self.refs.lock().unwrap().get(r#ref).cloned();
        Box::pin(async move { Ok(found) })
    }
}

fn fake_state(remote: Arc<FakeRemote>) -> Arc<AppState<crate::graph::GraphIndex>> {
    let dir = std::env::temp_dir().join(format!(
        "hoshizora-remote-{}-{}",
        std::process::id(),
        unique()
    ));
    AppState::with_remote(
        dir,
        in_process(|_| Ok(Graph::default())),
        RuntimeConfig::default(),
        GitOptions {
            allow_file_urls: true,
            ..Default::default()
        },
        remote,
        fake_clock(),
    )
}

async fn settle<Q: GraphQueries>(state: &AppState<Q>) {
    let settled = |list: &[Project]| {
        list.iter()
            .all(|p| matches!(p.status, ProjectStatus::Ready | ProjectStatus::Failed))
    };
    tokio::time::timeout(
        std::time::Duration::from_secs(120),
        state.wait_until(settled),
    )
    .await
    .expect("projects never settled");
}

fn fake_clock() -> Arc<dyn Clock> {
    Arc::new(hoshizora_model::clock::FakeClock::at_secs(1_800_000_000))
}

#[tokio::test]
async fn a_slow_clone_does_not_hold_up_indexing() {
    let state = fake_state(FakeRemote::new(&[]));
    std::fs::create_dir_all(&state.data_dir).unwrap();
    let cloning = state.clone_slot.lock().await;
    let git = state
        .register(git_spec("file:///nowhere/a/b", None, None))
        .unwrap();
    let dir = state.data_dir.clone();
    let path = state.add_path(&dir, None).unwrap();
    tokio::time::timeout(
        Duration::from_secs(60),
        state.wait_until(|list| {
            list.iter()
                .any(|p| p.id == path.id && p.status == ProjectStatus::Ready)
        }),
    )
    .await
    .expect("indexing waited for the clone");
    assert_eq!(state.get(&git.id).unwrap().status, ProjectStatus::Cloning);
    drop(cloning);
    settle(&state).await;
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

/// A ready git project at `commit`, inserted without cloning anything.
fn ready_git(
    state: &Arc<AppState<crate::graph::GraphIndex>>,
    url: &str,
    r#ref: Option<&str>,
    commit: &str,
) -> Project {
    let id = git::slug_for_url(url);
    let project = Project {
        name: id.clone(),
        id: id.clone(),
        source: ProjectSource::Git {
            url: url.into(),
            r#ref: r#ref.map(Into::into),
        },
        status: ProjectStatus::Ready,
        error: None,
        commit: Some(commit.into()),
        indexed_at: None,
        nodes: 0,
        edges: 0,
        services: Vec::new(),
        tracked_ref: None,
        indexed_ref: None,
        seen_version: None,
        recent_versions: Vec::new(),
        auto_refresh: false,
    };
    let root = state.repo_dir(&id);
    state.insert_ready(
        project,
        crate::graph::GraphIndex::new(Graph::default()),
        root,
        None,
    )
}

#[tokio::test]
async fn declared_metadata_merges_into_existing_registration() {
    let state = fake_state(FakeRemote::new(&[]));
    let url = "file:///nowhere/a/b";
    let existing = ready_git(&state, url, None, "abc");
    assert!(existing.services.is_empty());

    let merged = state
        .add_git(AddProject {
            url: url.into(),
            r#ref: None,
            name: Some("renamed".into()),
            services: vec!["b".into()],
        })
        .unwrap();
    assert_eq!(merged.id, existing.id);
    assert_eq!(merged.name, "renamed");
    assert_eq!(merged.services, vec!["b".to_string()]);
    assert_eq!(merged.status, ProjectStatus::Ready, "same ref: no rebuild");
    assert_eq!(merged.commit.as_deref(), Some("abc"));

    let kept = state
        .add_git(AddProject {
            url: url.into(),
            r#ref: None,
            name: None,
            services: Vec::new(),
        })
        .unwrap();
    assert_eq!(
        kept.services,
        vec!["b".to_string()],
        "empty declaration keeps services"
    );
    assert_eq!(kept.name, "renamed");

    let saved: Vec<Project> =
        serde_json::from_slice(&std::fs::read(state.data_dir.join("projects.json")).unwrap())
            .unwrap();
    assert_eq!(saved[0].services, vec!["b".to_string()]);

    let repinned = state
        .add_git(AddProject {
            url: url.into(),
            r#ref: Some("v2".into()),
            name: None,
            services: Vec::new(),
        })
        .unwrap();
    assert!(matches!(&repinned.source, ProjectSource::Git { r#ref: Some(r), .. } if r == "v2"));
    assert_eq!(
        repinned.status,
        ProjectStatus::Cloning,
        "new ref queues a rebuild"
    );
    assert_eq!(state.list().len(), 1);
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn another_spelling_of_a_registered_url_is_the_same_project() {
    let state = fake_state(FakeRemote::new(&[]));
    let existing = ready_git(&state, "https://github.com/a/b", None, "abc");
    for url in ["https://github.com/a/b.git", "https://GitHub.com/A/B/"] {
        let registered = state.register(git_spec(url, None, None)).unwrap();
        assert_eq!(registered.id, existing.id, "{url}");
        assert_eq!(registered.source, existing.source, "{url}");
    }
    assert_eq!(state.list().len(), 1);
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn periodic_check_skips_projects_not_opted_in() {
    let remote = FakeRemote::new(&[("HEAD", "moved")]);
    let state = fake_state(Arc::clone(&remote));
    let off = ready_git(&state, "file:///nowhere/p/off", None, "abc");
    let on = ready_git(&state, "file:///nowhere/p/on", None, "abc");

    state.refresh_all().await;
    assert_eq!(remote.calls(), 0, "nothing is checked by default");
    assert!(
        state
            .list()
            .iter()
            .all(|p| p.status == ProjectStatus::Ready)
    );

    state
        .update(
            &on.id,
            UpdateProject {
                auto_refresh: Some(true),
            },
        )
        .unwrap();
    state.refresh_all().await;
    assert_eq!(remote.calls(), 1);
    assert_eq!(state.get(&on.id).unwrap().status, ProjectStatus::Cloning);
    assert_eq!(state.get(&off.id).unwrap().status, ProjectStatus::Ready);
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn periodic_check_retries_transient_failures() {
    let remote = FakeRemote::new(&[("HEAD", "abc")]);
    let state = fake_state(Arc::clone(&remote));
    let dns = ready_git(&state, "file:///nowhere/f/dns", None, "abc");
    let auth = ready_git(&state, "file:///nowhere/f/auth", None, "abc");
    state.set_status(
        &dns.id,
        ProjectStatus::Failed,
        Some("git fetch failed: fatal: unable to access 'https://github.com/a/b/': Could not resolve host: github.com".into()),
    );
    state.set_status(
        &auth.id,
        ProjectStatus::Failed,
        Some("git fetch failed: fatal: Authentication failed".into()),
    );

    state.refresh_all().await;
    assert_eq!(state.get(&dns.id).unwrap().status, ProjectStatus::Cloning);
    assert_eq!(state.get(&auth.id).unwrap().status, ProjectStatus::Failed);
    assert_eq!(remote.calls(), 0, "a retry needs no remote check");
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn remote_check_reindexes_only_when_the_commit_moved() {
    let remote = FakeRemote::new(&[("HEAD", "abc"), ("main", "m1")]);
    let state = fake_state(Arc::clone(&remote));
    let unpinned = ready_git(&state, "file:///nowhere/x/unpinned", None, "abc");
    let pinned = ready_git(&state, "file:///nowhere/x/pinned", Some("main"), "m1");

    assert_eq!(
        state.refresh_project(&unpinned.id).await.unwrap(),
        Refresh::Unchanged
    );
    assert_eq!(
        state.refresh_project(&pinned.id).await.unwrap(),
        Refresh::Unchanged
    );
    assert_eq!(remote.calls(), 2);
    assert!(
        state
            .list()
            .iter()
            .all(|p| p.status == ProjectStatus::Ready)
    );

    remote.set("main", "m2");
    assert_eq!(
        state.refresh_project(&pinned.id).await.unwrap(),
        Refresh::Reindexing
    );
    assert_eq!(
        state.get(&pinned.id).unwrap().status,
        ProjectStatus::Cloning
    );
    assert_eq!(
        state.refresh_project(&pinned.id).await.unwrap(),
        Refresh::Skipped,
        "a project being rebuilt is not checked again"
    );
    assert_eq!(
        state.get(&unpinned.id).unwrap().status,
        ProjectStatus::Ready
    );
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn seen_version_moves_an_unpinned_project_to_its_tag() {
    let remote = FakeRemote::new(&[
        ("HEAD", "abc"),
        ("v1.2.0", "t1"),
        ("2.0.0", "t2"),
        ("main", "abc"),
    ]);
    let state = fake_state(Arc::clone(&remote));
    let vee = ready_git(&state, "file:///nowhere/t/vee", None, "abc");
    let bare = ready_git(&state, "file:///nowhere/t/bare", None, "abc");
    let missing = ready_git(&state, "file:///nowhere/t/missing", None, "abc");
    let pinned = ready_git(&state, "file:///nowhere/t/pinned", Some("main"), "abc");
    for (p, v) in [
        (&vee, "1.2.0"),
        (&bare, "2.0.0"),
        (&missing, "9.9.9"),
        (&pinned, "1.2.0"),
    ] {
        state
            .write()
            .iter_mut()
            .find(|e| e.project.id == p.id)
            .unwrap()
            .project
            .seen_version = Some(v.into());
    }

    assert_eq!(
        state.refresh_project(&vee.id).await.unwrap(),
        Refresh::Reindexing
    );
    let vee = state.get(&vee.id).unwrap();
    assert_eq!(vee.tracked_ref.as_deref(), Some("v1.2.0"));
    assert_eq!(vee.status, ProjectStatus::Cloning);

    assert_eq!(
        state.refresh_project(&bare.id).await.unwrap(),
        Refresh::Reindexing
    );
    assert_eq!(
        state.get(&bare.id).unwrap().tracked_ref.as_deref(),
        Some("2.0.0")
    );

    assert_eq!(
        state.refresh_project(&missing.id).await.unwrap(),
        Refresh::Unchanged,
        "no tag for the version: keep following HEAD"
    );
    assert_eq!(state.get(&missing.id).unwrap().tracked_ref, None);

    assert_eq!(
        state.refresh_project(&pinned.id).await.unwrap(),
        Refresh::Unchanged
    );
    assert_eq!(
        state.get(&pinned.id).unwrap().tracked_ref,
        None,
        "a declared ref is never overridden"
    );

    let saved: Vec<Project> =
        serde_json::from_slice(&std::fs::read(state.data_dir.join("projects.json")).unwrap())
            .unwrap();
    assert_eq!(saved[0].seen_version.as_deref(), Some("1.2.0"));
    assert_eq!(saved[0].tracked_ref.as_deref(), Some("v1.2.0"));
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

/// A second start on the data of `state`.
fn restarted_with(
    state: &AppState<crate::graph::GraphIndex>,
    remote: Arc<dyn Remote>,
) -> Arc<AppState<crate::graph::GraphIndex>> {
    AppState::with_remote(
        state.data_dir.clone(),
        in_process(|_| Ok(Graph::default())),
        RuntimeConfig::default(),
        GitOptions::default(),
        remote,
        fake_clock(),
    )
}

fn restarted(
    state: &AppState<crate::graph::GraphIndex>,
) -> Arc<AppState<crate::graph::GraphIndex>> {
    restarted_with(state, FakeRemote::new(&[]))
}

fn set_indexer(state: &AppState<crate::graph::GraphIndex>, id: &str, indexer: &str) {
    let mut graph = Graph::default();
    graph.meta.indexer = indexer.into();
    hoshizora_core::save(&graph, &state.graph_path(id)).unwrap();
}

#[tokio::test]
async fn a_restore_with_rebuilds_keeps_every_project_in_the_file() {
    let state = fake_state(FakeRemote::new(&[]));
    let old = ready_git(&state, "file:///nowhere/r/old", None, "abc");
    let current = ready_git(&state, "file:///nowhere/r/current", None, "abc");
    set_indexer(&state, &old.id, "0.0.0");
    set_indexer(&state, &current.id, hoshizora_core::INDEXER_VERSION);

    let next = restarted(&state);
    let cloning = next.clone_slot.lock().await;
    assert_eq!(next.restore().unwrap(), 2);
    assert_eq!(next.get(&old.id).unwrap().status, ProjectStatus::Cloning);
    assert_eq!(
        saved_projects(&next).len(),
        2,
        "a stop now loses no project"
    );
    drop(cloning);
    settle(&next).await;
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn a_rebuild_cut_off_by_a_stop_is_done_after_the_start() {
    let state = fake_state(FakeRemote::new(&[]));
    let mut ids = Vec::new();
    for (name, status, tracked, indexed) in [
        ("done", ProjectStatus::Ready, Some("v2"), Some("v2")),
        ("unknown", ProjectStatus::Ready, None, None),
        ("cloning", ProjectStatus::Cloning, None, None),
        ("indexing", ProjectStatus::Indexing, None, None),
        ("moved", ProjectStatus::Ready, Some("v2"), Some("v1")),
    ] {
        let p = ready_git(&state, &format!("file:///nowhere/c/{name}"), None, "abc");
        set_indexer(&state, &p.id, hoshizora_core::INDEXER_VERSION);
        let mut projects = state.write();
        let project = &mut projects.last_mut().unwrap().project;
        project.status = status;
        project.tracked_ref = tracked.map(Into::into);
        project.indexed_ref = indexed.map(Into::into);
        ids.push(p.id);
    }
    state.persist();

    let next = restarted(&state);
    let cloning = next.clone_slot.lock().await;
    next.restore().unwrap();
    let rebuilt: Vec<bool> = next.list().iter().map(|p| busy(p.status)).collect();
    assert_eq!(rebuilt, [false, false, true, true, true], "{ids:?}");
    drop(cloning);
    settle(&next).await;
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn a_rebuild_cut_off_twice_is_not_begun_a_third_time() {
    let state = fake_state(FakeRemote::new(&[]));
    let p = ready_git(&state, "file:///nowhere/c/heavy", None, "abc");
    set_indexer(&state, &p.id, hoshizora_core::INDEXER_VERSION);
    state.write().last_mut().unwrap().project.status = ProjectStatus::Indexing;
    state.persist();

    let second = restarted(&state);
    let _never_ends = second.clone_slot.lock().await;
    second.restore().unwrap();
    assert!(busy(second.get(&p.id).unwrap().status));

    let third = restarted(&state);
    third.restore().unwrap();
    let given_up = third.get(&p.id).unwrap();
    assert_eq!(given_up.status, ProjectStatus::Failed);
    assert_eq!(
        given_up.error.as_deref(),
        Some("the rebuild was cut off twice")
    );
    assert!(
        third.project_state(Some(&p.id)).is_ok(),
        "the old map stays"
    );

    third.reindex(&p.id).unwrap();
    settle(&third).await;
    assert_ne!(
        third.get(&p.id).unwrap().error.as_deref(),
        Some("the rebuild was cut off twice")
    );
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn a_failure_and_an_unfollowed_version_outlive_a_restart() {
    let state = fake_state(FakeRemote::new(&[]));
    let failed = ready_git(&state, "file:///nowhere/o/failed", None, "abc");
    let behind = ready_git(&state, "file:///nowhere/o/behind", None, "abc");
    for p in [&failed, &behind] {
        set_indexer(&state, &p.id, hoshizora_core::INDEXER_VERSION);
    }
    {
        let mut projects = state.write();
        projects[0].project.status = ProjectStatus::Failed;
        projects[0].project.error = Some("no such ref".into());
        projects[1].project.tracked_ref = Some("v1.0.0".into());
        projects[1].project.indexed_ref = Some("v1.0.0".into());
        projects[1].project.seen_version = Some("2.0.0".into());
    }
    state.persist();

    let remote = FakeRemote::new(&[("v2.0.0", "t2")]);
    let next = restarted_with(&state, remote);
    next.restore().unwrap();
    let shown = next.get(&failed.id).unwrap();
    assert_eq!(
        (shown.status, shown.error.as_deref()),
        (ProjectStatus::Failed, Some("no such ref"))
    );
    tokio::time::timeout(
        Duration::from_secs(20),
        next.wait_until(|list| list[1].tracked_ref.as_deref() == Some("v2.0.0")),
    )
    .await
    .expect("the version seen before the stop was forgotten");
    settle(&next).await;
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn a_check_that_failed_is_made_again_with_the_periodic_one() {
    let remote = FakeRemote::new(&[]);
    let state = fake_state(Arc::clone(&remote));
    let p = ready_git(&state, "file:///nowhere/o/offline", None, "abc");
    state.note_version(&p.id, "1.2.0");
    tokio::time::timeout(Duration::from_secs(20), async {
        while !state.recheck.lock().unwrap().contains(&p.id) || remote.calls() < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        drop(state.refresh_slot.lock().await);
    })
    .await
    .unwrap();
    remote.set("v1.2.0", "t1");
    state.refresh_all().await;
    let followed = state.get(&p.id).unwrap().tracked_ref;
    assert_eq!(followed.as_deref(), Some("v1.2.0"));
    settle(&state).await;
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn a_version_seen_during_a_rebuild_is_followed_after_it() {
    let remote = FakeRemote::new(&[("HEAD", "abc"), ("v1.2.0", "t1")]);
    let state = fake_state(Arc::clone(&remote));
    let p = ready_git(&state, "file:///nowhere/w/version", None, "abc");
    let cloning = state.clone_slot.lock().await;
    state.reindex(&p.id).unwrap();
    state.note_version(&p.id, "1.2.0");
    tokio::task::yield_now().await;
    drop(state.refresh_slot.lock().await);
    assert_eq!(remote.calls(), 0, "busy: nothing is asked yet");
    drop(cloning);
    tokio::time::timeout(
        Duration::from_secs(60),
        state.wait_until(|list| list[0].tracked_ref.as_deref() == Some("v1.2.0")),
    )
    .await
    .expect("the version was forgotten");
    settle(&state).await;
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn a_ref_declared_during_a_rebuild_is_checked_after_it() {
    let remote = FakeRemote::new(&[("v9", "t9")]);
    let state = fake_state(Arc::clone(&remote));
    let url = "file:///nowhere/w/ref";
    let p = ready_git(&state, url, None, "abc");
    let cloning = state.clone_slot.lock().await;
    state.reindex(&p.id).unwrap();
    state.register(git_spec(url, Some("v9"), None)).unwrap();
    drop(cloning);
    tokio::time::timeout(Duration::from_secs(60), async {
        while remote.calls() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the new ref was never compared with the indexed commit");
    settle(&state).await;
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

/// Another task renames the project and saves, at once if the save slot is free, else later.
fn rename_and_save(
    state: &AppState<crate::graph::GraphIndex>,
    id: &str,
    name: &str,
) -> Result<(), &'static str> {
    for entry in state.write().iter_mut().filter(|e| e.project.id == id) {
        entry.project.name = name.into();
    }
    drop(state.save_slot.try_lock().map_err(|_| "slot is held")?);
    state.save().unwrap();
    Ok(())
}

fn saved_projects(state: &AppState<crate::graph::GraphIndex>) -> Vec<Project> {
    serde_json::from_slice(&std::fs::read(state.registry_path()).unwrap()).unwrap()
}

#[test]
fn a_save_never_overwrites_a_newer_one() {
    let state = fake_state(FakeRemote::new(&[]));
    let id = ready_git(&state, "file:///nowhere/s/ave", None, "abc").id;

    for overlap_in_write in [false, true] {
        let name = format!("newer-{overlap_in_write}");
        let mut other = Ok(());
        let mut other_in_write = Ok(());
        state
            .save_with(
                || {
                    let snapshot = state.list();
                    if !overlap_in_write {
                        other = rename_and_save(&state, &id, &name);
                    }
                    snapshot
                },
                |projects| {
                    if overlap_in_write {
                        other_in_write = rename_and_save(&state, &id, &name);
                    }
                    write_atomic(&state.registry_path(), &serde_json::to_vec(projects)?)?;
                    Ok(())
                },
            )
            .unwrap();
        if other.is_err() || other_in_write.is_err() {
            state.save().unwrap();
        }
        assert_eq!(saved_projects(&state)[0].name, name);
    }
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[test]
fn corrupt_registry_is_moved_aside_and_the_server_starts_empty() {
    let state = fake_state(FakeRemote::new(&[]));
    std::fs::create_dir_all(&state.data_dir).unwrap();
    let path = state.registry_path();
    let contents: [&[u8]; 3] = [b"[{\"id\":", b"", b"\xff\xfe"];
    for bytes in contents {
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(state.restore().unwrap(), 0);
        assert!(state.list().is_empty());
        assert!(!path.exists());
    }
    let aside = |suffix: &str| {
        std::fs::read(
            state
                .data_dir
                .join(format!("projects.json.corrupt-1800000000{suffix}")),
        )
        .unwrap()
    };
    assert_eq!(aside(""), contents[0], "the first one is kept");
    assert_eq!(aside("-2"), contents[1]);
    assert_eq!(aside("-3"), contents[2]);

    ready_git(&state, "file:///nowhere/c/orrupt", None, "abc");
    assert_eq!(saved_projects(&state).len(), 1);
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn alternating_versions_settle_on_the_newest() {
    let state = fake_state(FakeRemote::new(&[]));
    let p = ready_git(&state, "file:///nowhere/v/alt", None, "abc");
    assert_eq!(state.observe_version(&p.id, "0.31.0", 0), Some(true));
    let mut refreshes = 0;
    for i in 0..200u64 {
        let version = if i % 2 == 0 {
            "0.31.0"
        } else {
            "0.32.0-beta.2"
        };
        if state.observe_version(&p.id, version, 1_000 + i * 30) == Some(true) {
            refreshes += 1;
        }
    }
    assert_eq!(refreshes, 1);
    let got = state.get(&p.id).unwrap();
    assert_eq!(got.seen_version.as_deref(), Some("0.32.0-beta.2"));
    assert_eq!(got.recent_versions.len(), 2);
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn a_flood_of_versions_is_bounded_and_checked_once() {
    let remote = FakeRemote::new(&[("HEAD", "abc")]);
    let state = fake_state(Arc::clone(&remote));
    let p = ready_git(&state, "file:///nowhere/v/flood", None, "abc");
    let saved_before = std::fs::read(state.registry_path()).unwrap();

    let slot = state.refresh_slot.lock().await;
    for n in 0..1_000 {
        state.note_version(&p.id, &format!("1.0.{n}"));
    }
    tokio::task::yield_now().await;
    let got = state.get(&p.id).unwrap();
    assert_eq!(got.recent_versions.len(), VERSIONS_KEPT);
    assert_eq!(got.seen_version.as_deref(), Some("1.0.999"));
    assert_eq!(
        std::fs::read(state.registry_path()).unwrap(),
        saved_before,
        "nothing is written on the ingest path"
    );
    drop(slot);
    let _ = state.refresh_slot.lock().await;
    assert_eq!(remote.calls(), 3, "one check: v1.0.999, 1.0.999 and HEAD");

    state.flush();
    assert_eq!(
        saved_projects(&state)[0].recent_versions.len(),
        VERSIONS_KEPT
    );
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn the_versions_kept_are_the_last_seen() {
    let state = fake_state(FakeRemote::new(&[]));
    let p = ready_git(&state, "file:///nowhere/v/kept", None, "abc");
    for n in 0..VERSIONS_KEPT as u64 {
        state.observe_version(&p.id, &format!("1.{n}.0"), 1_000 + n);
    }
    state.observe_version(&p.id, "1.0.0", 1_100);
    state.observe_version(&p.id, "0.9.0", 1_101);
    let kept: Vec<String> = state
        .get(&p.id)
        .unwrap()
        .recent_versions
        .into_iter()
        .map(|v| v.version)
        .collect();
    assert_eq!(kept.len(), VERSIONS_KEPT);
    assert!(kept.contains(&"1.0.0".into()), "seen again: {kept:?}");
    assert!(!kept.contains(&"1.1.0".into()), "the oldest: {kept:?}");
    assert!(kept.contains(&"0.9.0".into()), "the current one: {kept:?}");
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn implausible_versions_are_ignored() {
    let state = fake_state(FakeRemote::new(&[]));
    let p = ready_git(&state, "file:///nowhere/v/odd", None, "abc");
    let long = format!("1.0.0-{}", "x".repeat(VERSION_MAX_BYTES));
    for version in ["", "latest", "9f2c1ab", "1.2.3.4", &long] {
        assert_eq!(state.observe_version(&p.id, version, 10), None, "{version}");
    }
    assert!(state.get(&p.id).unwrap().recent_versions.is_empty());
    for version in ["v1.2.3", "1.2.3-beta.1", "1.2.4+build.5", "2"] {
        assert!(
            state.observe_version(&p.id, version, 10).is_some(),
            "{version}"
        );
    }
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn a_newer_version_that_stops_being_seen_ages_out() {
    let state = fake_state(FakeRemote::new(&[]));
    let p = ready_git(&state, "file:///nowhere/v/rollback", None, "abc");
    assert_eq!(state.observe_version(&p.id, "1.1.0", 0), Some(true));
    assert_eq!(state.observe_version(&p.id, "1.0.0", 10), Some(false));
    assert_eq!(state.observe_version(&p.id, "1.0.0", 20), None);
    assert_eq!(
        state.observe_version(&p.id, "1.0.0", VERSION_TTL_SECS + 5),
        Some(true),
        "rollback followed once 1.1.0 aged out"
    );
    let got = state.get(&p.id).unwrap();
    assert_eq!(got.seen_version.as_deref(), Some("1.0.0"));
    assert_eq!(got.recent_versions.len(), 1);
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[tokio::test]
async fn a_saved_seen_version_counts_as_recent() {
    let state = fake_state(FakeRemote::new(&[]));
    let p = ready_git(&state, "file:///nowhere/v/legacy", None, "abc");
    state
        .write()
        .iter_mut()
        .find(|e| e.project.id == p.id)
        .unwrap()
        .project
        .seen_version = Some("0.32.0-beta.2".into());
    assert_eq!(state.observe_version(&p.id, "0.31.0", 100), Some(false));
    assert_eq!(
        state.get(&p.id).unwrap().seen_version.as_deref(),
        Some("0.32.0-beta.2")
    );
    let _ = std::fs::remove_dir_all(&state.data_dir);
}

#[test]
fn projects_saved_without_recent_versions_still_load() {
    let json = r#"[{"id":"a","name":"a","source":{"kind":"git","url":"https://x/a","ref":null},
        "status":"ready","error":null,"commit":null,"indexed_at":null,"nodes":0,"edges":0,
        "services":[],"seen_version":"1.0.0"}]"#;
    let projects: Vec<Project> = serde_json::from_str(json).unwrap();
    assert!(projects[0].recent_versions.is_empty());
    assert!(
        !serde_json::to_string(&projects[0])
            .unwrap()
            .contains("recent_versions")
    );
}

#[test]
fn semver_precedence() {
    use std::cmp::Ordering::*;
    for (a, b, want) in [
        ("0.32.0-beta.2", "0.31.0", Greater),
        ("0.32.0-beta.2", "0.32.0", Less),
        ("v1.2.0", "1.2.0", Equal),
        ("1.10.0", "1.9.0", Greater),
        ("1.0.0-alpha", "1.0.0-alpha.1", Less),
        ("1.0.0-beta.2", "1.0.0-beta.11", Less),
        ("1.0.0-alpha.beta", "1.0.0-alpha.1", Greater),
        ("1.0.0+build.5", "1.0.0", Equal),
        ("abc1234", "0.0.1", Less),
    ] {
        assert_eq!(compare_versions(a, b), want, "{a} vs {b}");
    }
}

#[test]
fn version_tag_candidates() {
    assert_eq!(version_tags("1.2.0"), vec!["v1.2.0", "1.2.0"]);
    assert_eq!(
        version_tags("v0.29.0-beta.1"),
        vec!["v0.29.0-beta.1", "0.29.0-beta.1"]
    );
    assert!(version_tags("--bad").is_empty());
}

#[test]
fn url_or_path() {
    assert!(is_url("https://github.com/a/b"));
    assert!(is_url("git@github.com:a/b"));
    assert!(!is_url("./src"));
    assert!(!is_url("/tmp/repo"));
    assert_eq!(path_slug(Path::new("/tmp/My Repo")), "my-repo");
}
