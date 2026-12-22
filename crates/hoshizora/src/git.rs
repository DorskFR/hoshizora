//! Shallow clones and updates of project repositories through the `git` binary.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, bail};
use tokio::process::Command;

use crate::disk::{DiskLimits, LimitExceeded};

#[derive(Clone, Default)]
pub struct GitOptions {
    /// `HOSHIZORA_GIT_TOKEN`: sent as basic auth for `https://github.com/` URLs; never logged
    /// and never written into the clone's remote URL.
    pub token: Option<String>,
    pub timeout: Option<Duration>,
    /// Test hook: accept `file://` URLs, which the API always refuses.
    pub allow_file_urls: bool,
    /// Tries of a clone, fetch or ls-remote failing with a transient network error; the delay
    /// doubles after each failed try, up to [`MAX_RETRY_DELAY`].
    pub attempts: u32,
    pub retry_delay: Duration,
    /// Checked before, during and after a clone or fetch.
    pub limits: Option<DiskLimits>,
    #[cfg(test)]
    pub program: Option<PathBuf>,
}

const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);
const LIMIT_CHECK_INTERVAL: Duration = Duration::from_secs(1);

impl GitOptions {
    pub fn from_env() -> Self {
        Self {
            token: std::env::var("HOSHIZORA_GIT_TOKEN")
                .ok()
                .filter(|t| !t.is_empty()),
            timeout: Some(Duration::from_secs(600)),
            attempts: 4,
            retry_delay: Duration::from_secs(1),
            ..Default::default()
        }
    }
}

/// Accepts `https://host/...`, `ssh://...` and `git@host:owner/repo`; refuses anything that
/// `git` could read from the local filesystem or interpret as an option.
pub fn validate_url(url: &str, allow_file: bool) -> anyhow::Result<()> {
    let url = url.trim();
    if url.is_empty() || url.starts_with('-') || url.chars().any(char::is_whitespace) {
        bail!("invalid git url");
    }
    let ok = url.starts_with("https://")
        || url.starts_with("ssh://")
        || is_scp_url(url)
        || (allow_file && url.starts_with("file://"));
    if !ok {
        bail!("url must be https://, ssh:// or git@host:path");
    }
    Ok(())
}

/// `git@host:path`. With a `/` before the first `:`, git reads the string as a local path.
fn is_scp_url(url: &str) -> bool {
    url.strip_prefix("git@")
        .and_then(|rest| rest.split_once(':'))
        .is_some_and(|(host, path)| {
            !host.is_empty() && !host.starts_with('-') && !host.contains('/') && !path.is_empty()
        })
}

/// Equal for two spellings of one repository URL: trailing `/`, `.git` and host case are
/// ignored, and so is path case on github.com.
pub fn same_repo_key(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let host_start = url.find("://").map_or(0, |i| i + 3);
    let separator = if host_start == 0 { ':' } else { '/' };
    let host_end = url[host_start..]
        .find(separator)
        .map_or(url.len(), |i| host_start + i);
    let authority = url[..host_end].to_ascii_lowercase();
    let host = authority[host_start..]
        .rsplit_once('@')
        .map_or(&authority[host_start..], |(_, h)| h);
    let path = &url[host_end..];
    if host == "github.com" {
        authority + &path.to_ascii_lowercase()
    } else {
        authority + path
    }
}

pub fn validate_ref(r#ref: &str) -> anyhow::Result<()> {
    if r#ref.is_empty()
        || r#ref.starts_with('-')
        || r#ref.chars().any(|c| c.is_whitespace() || c == ':')
    {
        bail!("invalid git ref");
    }
    Ok(())
}

/// `owner-repo` of a git URL, lowercased and URL-safe.
pub fn slug_for_url(url: &str) -> String {
    let url = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/').map_or("", |(_, p)| p),
        None => url.split_once(':').map_or(url, |(_, p)| p),
    };
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let tail = parts.len().saturating_sub(2);
    slugify(&parts[tail..].join("-"))
}

pub fn slugify(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "project".into()
    } else {
        out
    }
}

/// Whether a git error is a network hiccup worth retrying rather than a bad URL, ref or
/// credential.
pub fn is_transient(error: &str) -> bool {
    const PERMANENT: &[&str] = &[
        "Authentication failed",
        "Repository not found",
        "could not read Username",
        "could not read Password",
        "Permission denied",
        "returned error: 401",
        "returned error: 403",
        "returned error: 404",
    ];
    const TRANSIENT: &[&str] = &[
        "Could not resolve host",
        "Connection timed out",
        "Connection reset",
        "Failed to connect",
        "early EOF",
        "RPC failed",
        "TLS",
        "gnutls_handshake",
    ];
    if PERMANENT.iter().any(|p| error.contains(p)) {
        return false;
    }
    TRANSIENT.iter().any(|p| error.contains(p))
        || error
            .match_indices("returned error: 5")
            .any(|(i, m)| error[i + m.len()..].starts_with(|c: char| c.is_ascii_digit()))
}

fn program(_opts: &GitOptions) -> PathBuf {
    #[cfg(test)]
    if let Some(p) = &_opts.program {
        return p.clone();
    }
    PathBuf::from("git")
}

fn command(opts: &GitOptions, url: Option<&str>) -> Command {
    let mut cmd = Command::new(program(opts));
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let (Some(token), Some(url)) = (&opts.token, url)
        && url.starts_with("https://github.com/")
    {
        let header = format!(
            "http.extraheader=Authorization: Basic {}",
            base64(format!("x-access-token:{token}").as_bytes())
        );
        cmd.arg("-c").arg(header);
    }
    cmd
}

/// Runs git, stopping it at the timeout or once `written`, the tree it writes to, breaks the
/// disk limits.
async fn run(
    opts: &GitOptions,
    cmd: &mut Command,
    what: &str,
    written: Option<&Path>,
) -> anyhow::Result<String> {
    #[cfg(unix)]
    cmd.process_group(0);
    let child = cmd.spawn().with_context(|| format!("running git {what}"))?;
    let pid = child.id();
    let mut output = std::pin::pin!(child.wait_with_output());
    let output = tokio::select! {
        output = &mut output => output.with_context(|| format!("running git {what}"))?,
        reason = must_stop(opts, what, written) => {
            kill_group(pid);
            let _ = output.await;
            return Err(reason);
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("git {what} failed: {}", stderr.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

async fn must_stop(opts: &GitOptions, what: &str, written: Option<&Path>) -> anyhow::Error {
    let started = tokio::time::Instant::now();
    loop {
        let left = opts.timeout.map(|t| t.saturating_sub(started.elapsed()));
        if let (Some(timeout), Some(Duration::ZERO)) = (opts.timeout, left) {
            return anyhow::anyhow!("git {what} timed out after {timeout:?}");
        }
        tokio::time::sleep(left.map_or(LIMIT_CHECK_INTERVAL, |l| l.min(LIMIT_CHECK_INTERVAL)))
            .await;
        if let Some(dir) = written
            && let Err(e) = check_limits(opts, dir).await
        {
            return e.into();
        }
    }
}

async fn check_limits(opts: &GitOptions, dir: &Path) -> Result<(), LimitExceeded> {
    let Some(limits) = opts.limits else {
        return Ok(());
    };
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || limits.check(&dir))
        .await
        .unwrap_or(Ok(()))
}

/// Kills git with the transport and pack processes it started, which would otherwise keep
/// writing to the clone for a moment.
#[cfg(unix)]
fn kill_group(pid: Option<u32>) {
    if let Some(pid) = pid
        .and_then(|p| i32::try_from(p).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
}

#[cfg(not(unix))]
fn kill_group(_pid: Option<u32>) {}

/// [`run`], tried again with backoff while it fails with a transient error. `scratch` is
/// deleted before each new try so a clone starts from an empty destination.
async fn run_network(
    opts: &GitOptions,
    cmd: &mut Command,
    what: &str,
    written: Option<&Path>,
    scratch: Option<&Path>,
) -> anyhow::Result<String> {
    let mut delay = opts.retry_delay;
    let mut attempt = 1;
    loop {
        match run(opts, cmd, what, written).await {
            Err(e) if attempt < opts.attempts && is_transient(&format!("{e:#}")) => {
                tracing::warn!(attempt, error = %e, "git {what} failed, retrying in {delay:?}");
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(MAX_RETRY_DELAY);
                attempt += 1;
                if let Some(dir) = scratch {
                    let _ = std::fs::remove_dir_all(dir);
                }
            }
            result => return result,
        }
    }
}

pub async fn clone(
    opts: &GitOptions,
    url: &str,
    r#ref: Option<&str>,
    dest: &Path,
) -> anyhow::Result<()> {
    validate_url(url, opts.allow_file_urls)?;
    if let Some(r) = r#ref {
        validate_ref(r)?;
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut cmd = command(opts, Some(url));
    cmd.args(["clone", "--depth", "1", "--single-branch", "--quiet"]);
    if let Some(r) = r#ref {
        cmd.args(["--branch", r]);
    }
    cmd.arg("--").arg(url).arg(dest);
    check_limits(opts, dest).await?;
    tracing::info!(url, dest = %dest.display(), "cloning");
    let mut result = run_network(opts, &mut cmd, "clone", Some(dest), Some(dest))
        .await
        .map(drop);
    if result.is_ok() {
        result = check_limits(opts, dest).await.map_err(Into::into);
    }
    if result.is_err() {
        // What is left has a `.git` and would be taken for a clone to update.
        let _ = std::fs::remove_dir_all(dest);
    }
    result
}

/// Fetches the latest commit of `ref` (or the cloned branch) and resets the checkout to it.
/// After a [`LimitExceeded`] error the clone may be half written.
pub async fn update(
    opts: &GitOptions,
    url: &str,
    r#ref: Option<&str>,
    dest: &Path,
) -> anyhow::Result<()> {
    let mut cmd = command(opts, Some(url));
    cmd.current_dir(dest)
        .args(["fetch", "--depth", "1", "--quiet", "origin"]);
    if let Some(r) = r#ref {
        validate_ref(r)?;
        cmd.arg(r);
    }
    run_network(opts, &mut cmd, "fetch", Some(dest), None).await?;
    let mut cmd = command(opts, None);
    cmd.current_dir(dest)
        .args(["reset", "--hard", "--quiet", "FETCH_HEAD"]);
    run(opts, &mut cmd, "reset", Some(dest)).await?;
    check_limits(opts, dest).await.map_err(Into::into)
}

/// Commit `ref` (a branch, tag or `HEAD`) points at on the remote, without a clone; `None`
/// when the remote has no such ref. Annotated tags resolve to the tagged commit.
pub async fn ls_remote(
    opts: &GitOptions,
    url: &str,
    r#ref: &str,
) -> anyhow::Result<Option<String>> {
    validate_url(url, opts.allow_file_urls)?;
    validate_ref(r#ref)?;
    let mut cmd = command(opts, Some(url));
    cmd.args(["ls-remote", "--quiet", "--"]).arg(url);
    if r#ref == "HEAD" {
        cmd.arg("HEAD");
    } else {
        cmd.arg(format!("refs/heads/{ref}", ref = r#ref))
            .arg(format!("refs/tags/{ref}", ref = r#ref))
            .arg(format!("refs/tags/{ref}^{{}}", ref = r#ref));
    }
    let out = run_network(opts, &mut cmd, "ls-remote", None, None).await?;
    Ok(parse_ls_remote(&out, r#ref))
}

fn parse_ls_remote(out: &str, r#ref: &str) -> Option<String> {
    let lines: Vec<(&str, &str)> = out
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(sha, name)| (sha.trim(), name.trim()))
        .collect();
    let pick = |name: &str| {
        lines
            .iter()
            .find(|(_, n)| *n == name)
            .map(|(s, _)| (*s).to_string())
    };
    if r#ref == "HEAD" {
        return pick("HEAD");
    }
    pick(&format!("refs/heads/{ref}", ref = r#ref))
        .or_else(|| pick(&format!("refs/tags/{ref}^{{}}", ref = r#ref)))
        .or_else(|| pick(&format!("refs/tags/{ref}", ref = r#ref)))
}

pub async fn head(opts: &GitOptions, dest: &Path) -> anyhow::Result<String> {
    let mut cmd = command(opts, None);
    cmd.current_dir(dest).args(["rev-parse", "HEAD"]);
    run(opts, &mut cmd, "rev-parse", None).await
}

/// Extracts `rev` of a local repository into `dest` with `git archive | tar`, without touching
/// the repository's worktree or index.
pub fn archive(repo: &Path, rev: &str, dest: &Path) -> anyhow::Result<()> {
    validate_ref(rev)?;
    std::fs::create_dir_all(dest)?;
    let mut git = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["archive", "--format=tar", rev])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running git archive")?;
    let stdout = git.stdout.take().context("git archive stdout")?;
    let tar = std::process::Command::new("tar")
        .arg("-x")
        .arg("-C")
        .arg(dest)
        .stdin(stdout)
        .stderr(Stdio::piped())
        .output()
        .context("running tar")?;
    let git = git.wait_with_output()?;
    if !git.status.success() {
        bail!(
            "git archive {rev} failed: {}",
            String::from_utf8_lossy(&git.stderr).trim()
        );
    }
    if !tar.status.success() {
        bail!(
            "extracting {rev} failed: {}",
            String::from_utf8_lossy(&tar.stderr).trim()
        );
    }
    Ok(())
}

/// Head-side line ranges (inclusive) of every hunk between two revisions, by file.
pub fn changed_lines(
    repo: &Path,
    base: &str,
    head: &str,
) -> anyhow::Result<BTreeMap<String, Vec<(u32, u32)>>> {
    validate_ref(base)?;
    validate_ref(head)?;
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["diff", "--unified=0", "--no-color", base, head])
        .stdin(Stdio::null())
        .output()
        .context("running git diff")?;
    if !out.status.success() {
        bail!(
            "git diff {base} {head} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(parse_hunks(&String::from_utf8_lossy(&out.stdout)))
}

fn parse_hunks(diff: &str) -> BTreeMap<String, Vec<(u32, u32)>> {
    let mut out: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
    let mut file: Option<String> = None;
    for line in diff.lines() {
        if let Some(path) = line.strip_prefix("+++ ") {
            file = path.strip_prefix("b/").map(str::to_owned);
        } else if let (Some(f), Some(rest)) = (&file, line.strip_prefix("@@ ")) {
            let Some(plus) = rest.split(' ').find_map(|w| w.strip_prefix('+')) else {
                continue;
            };
            let (start, count) = match plus.split_once(',') {
                Some((s, c)) => (s.parse().unwrap_or(0), c.parse().unwrap_or(0)),
                None => (plus.parse().unwrap_or(0), 1u32),
            };
            if count > 0 {
                out.entry(f.clone())
                    .or_default()
                    .push((start, start + count - 1));
            }
        }
    }
    out
}

fn base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique() -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    }

    #[test]
    fn slugs() {
        assert_eq!(
            slug_for_url("https://github.com/DorskFR/hoshizora"),
            "dorskfr-hoshizora"
        );
        assert_eq!(
            slug_for_url("https://github.com/DorskFR/hoshizora.git/"),
            "dorskfr-hoshizora"
        );
        assert_eq!(
            slug_for_url("git@github.com:tokio-rs/mini-redis.git"),
            "tokio-rs-mini-redis"
        );
        assert_eq!(slug_for_url("ssh://git@host/Owner/Re_po"), "owner-re-po");
        assert_eq!(slug_for_url("https://host/repo"), "repo");
        assert_eq!(slug_for_url("https://host/a/b/c.git"), "b-c");
        assert_eq!(slugify("///"), "project");
    }

    #[test]
    fn url_validation() {
        for ok in [
            "https://github.com/a/b",
            "ssh://git@github.com/a/b.git",
            "git@github.com:a/b.git",
        ] {
            validate_url(ok, false).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
        for bad in [
            "file:///etc",
            "/etc/passwd",
            "./repo",
            "http://github.com/a/b",
            "-c core.foo=bar",
            "https://x y",
            "",
            "ext::sh -c 'id'",
            "git@x/y:z",
            "git@x/../../tmp/r:y",
            "git@:a/b",
            "git@-oProxyCommand=id:a/b",
            "git@github.com:",
            "git@github.com",
        ] {
            assert!(validate_url(bad, false).is_err(), "{bad}");
        }
        validate_url("file:///tmp/x", true).unwrap();
        assert!(validate_ref("--upload-pack=x").is_err());
        assert!(validate_ref("main").is_ok());
    }

    #[test]
    fn spellings_of_one_repo_share_a_key() {
        for (a, b) in [
            ("https://github.com/a/b", "https://github.com/A/B.git/"),
            ("https://github.com/a/b", "https://GitHub.com/a/b/"),
            ("git@github.com:a/b", "git@GitHub.com:A/b.git"),
            ("ssh://git@github.com/a/b", "ssh://git@github.com/A/b.git"),
            ("https://Git.example/a/b.git", "https://git.example/a/b"),
        ] {
            assert_eq!(same_repo_key(a), same_repo_key(b), "{a} {b}");
        }
        for (a, b) in [
            ("https://git.example/a/b", "https://git.example/A/b"),
            ("https://github.com/a/b", "https://github.com/a/c"),
            ("https://github.com/a/b", "https://gitlab.com/a/b"),
        ] {
            assert_ne!(same_repo_key(a), same_repo_key(b), "{a} {b}");
        }
    }

    #[test]
    fn hunks_to_head_ranges() {
        let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -3 +3,2 @@ fn x\n+a\n+b\n@@ -10,2 +12 @@\n-c\n+d\n@@ -20 +21,0 @@\n-e\ndiff --git a/gone.rs b/gone.rs\n--- a/gone.rs\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-x\n";
        let ranges = parse_hunks(diff);
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges["src/a.rs"], vec![(3, 4), (12, 12)]);
    }

    #[test]
    fn ls_remote_picks_branch_then_peeled_tag() {
        let out = "aaa\trefs/heads/main\nbbb\trefs/tags/v1\nccc\trefs/tags/v1^{}\nddd\tHEAD\n";
        assert_eq!(parse_ls_remote(out, "main").as_deref(), Some("aaa"));
        assert_eq!(parse_ls_remote(out, "v1").as_deref(), Some("ccc"));
        assert_eq!(parse_ls_remote(out, "HEAD").as_deref(), Some("ddd"));
        assert_eq!(
            parse_ls_remote("bbb\trefs/tags/v2\n", "v2").as_deref(),
            Some("bbb")
        );
        assert_eq!(parse_ls_remote(out, "v3"), None);
        assert_eq!(parse_ls_remote("", "main"), None);
    }

    #[tokio::test]
    async fn ls_remote_resolves_annotated_tag_to_its_commit() {
        let dir = std::env::temp_dir().join(format!(
            "hoshizora-lsremote-{}-{}",
            std::process::id(),
            unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&dir)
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
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&["tag", "-a", "v1", "-m", "release"]);
        let commit = git(&["rev-parse", "HEAD"]);
        assert_ne!(
            git(&["rev-parse", "v1"]),
            commit,
            "tag object differs from commit"
        );

        let opts = GitOptions {
            allow_file_urls: true,
            ..Default::default()
        };
        let url = format!("file://{}", dir.display());
        assert_eq!(ls_remote(&opts, &url, "v1").await.unwrap(), Some(commit));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transient_errors() {
        for e in [
            "git fetch failed: fatal: unable to access 'https://github.com/a/b/': Could not resolve host: github.com",
            "fatal: unable to access 'x': Failed to connect to github.com port 443",
            "error: RPC failed; curl 56 Connection reset by peer\nfatal: early EOF",
            "fatal: unable to access 'x': The requested URL returned error: 503",
            "fatal: unable to access 'x': gnutls_handshake() failed",
        ] {
            assert!(is_transient(e), "{e}");
        }
        for e in [
            "fatal: Authentication failed for 'https://github.com/a/b/'",
            "remote: Repository not found.\nfatal: repository 'x' not found",
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
            "fatal: unable to access 'x': The requested URL returned error: 404",
            "fatal: unable to access 'x': The requested URL returned error: 403",
            "fatal: unable to access 'x': The requested URL returned error: 5",
            "fatal: Remote branch nope not found in upstream origin",
        ] {
            assert!(!is_transient(e), "{e}");
        }
    }

    /// A `git` that fails with `message` on its first `fails` runs, then reports `abc` as HEAD.
    fn fake_git(name: &str, fails: u32, message: &str) -> (GitOptions, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "hoshizora-fakegit-{name}-{}-{}",
            std::process::id(),
            unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fails"), fails.to_string()).unwrap();
        std::fs::write(dir.join("message"), message).unwrap();
        let script = dir.join("git");
        std::os::unix::fs::symlink(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-git"),
            &script,
        )
        .unwrap();
        let opts = GitOptions {
            attempts: 4,
            program: Some(script),
            ..Default::default()
        };
        (opts, dir)
    }

    fn runs(dir: &Path) -> u32 {
        std::fs::read_to_string(dir.join("git.count"))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    #[tokio::test]
    async fn transient_failures_are_retried() {
        let url = "https://github.com/a/b";
        let (opts, dir) = fake_git("transient", 2, "Could not resolve host: github.com");
        assert_eq!(
            ls_remote(&opts, url, "HEAD").await.unwrap().as_deref(),
            Some("abc")
        );
        assert_eq!(runs(&dir), 3);
        let _ = std::fs::remove_dir_all(&dir);

        let (opts, dir) = fake_git("exhausted", 10, "Connection timed out");
        let err = ls_remote(&opts, url, "HEAD").await.unwrap_err();
        assert!(
            format!("{err:#}").contains("Connection timed out"),
            "{err:#}"
        );
        assert_eq!(runs(&dir), 4, "gives up after the configured attempts");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn auth_failures_are_not_retried() {
        let (opts, dir) = fake_git(
            "auth",
            10,
            "Authentication failed for 'https://github.com/a/b/'",
        );
        let err = ls_remote(&opts, "https://github.com/a/b", "HEAD")
            .await
            .unwrap_err();
        assert!(
            format!("{err:#}").contains("Authentication failed"),
            "{err:#}"
        );
        assert_eq!(runs(&dir), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn clone_retries_from_an_empty_destination() {
        let (opts, dir) = fake_git("clone", 1, "early EOF");
        let dest = dir.join("dest");
        std::fs::create_dir_all(dest.join("partial")).unwrap();
        clone(&opts, "https://github.com/a/b", None, &dest)
            .await
            .unwrap();
        assert_eq!(runs(&dir), 2);
        assert!(
            !dest.exists(),
            "the partial clone was cleared before retrying"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `git` that writes 3 MB into the destination, then hangs in a child process.
    fn hanging_git(name: &str) -> (GitOptions, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "hoshizora-hanging-{name}-{}-{}",
            std::process::id(),
            unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let opts = GitOptions {
            attempts: 1,
            program: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hanging-git")),
            ..Default::default()
        };
        (opts, dir)
    }

    fn limits(max_repo_bytes: u64, min_free_bytes: u64) -> Option<DiskLimits> {
        Some(DiskLimits {
            max_repo_bytes,
            min_free_bytes,
        })
    }

    #[tokio::test]
    async fn a_clone_over_the_size_limit_is_stopped_and_deleted() {
        let (mut opts, dir) = hanging_git("size");
        opts.limits = limits(2_000_000, 0);
        let dest = dir.join("dest");
        let cloning = clone(&opts, "https://github.com/a/b", None, &dest);
        let err = tokio::time::timeout(Duration::from_secs(30), cloning)
            .await
            .expect("git was not stopped")
            .unwrap_err();
        assert!(err.is::<LimitExceeded>(), "{err:#}");
        assert!(err.to_string().contains("larger than 2 MB"), "{err:#}");
        assert!(!is_transient(&err.to_string()));
        assert!(!dest.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_clone_is_stopped_at_the_timeout_and_deleted() {
        let (mut opts, dir) = hanging_git("timeout");
        opts.timeout = Some(Duration::from_millis(500));
        let dest = dir.join("dest");
        let cloning = clone(&opts, "https://github.com/a/b", None, &dest);
        let err = tokio::time::timeout(Duration::from_secs(30), cloning)
            .await
            .expect("git was not stopped")
            .unwrap_err();
        assert!(err.to_string().contains("timed out after 500ms"), "{err:#}");
        assert!(!dest.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_clone_does_not_start_on_a_full_disk() {
        let (mut opts, dir) = fake_git("full", 0, "");
        opts.limits = limits(u64::MAX, u64::MAX);
        let err = clone(&opts, "https://github.com/a/b", None, &dir.join("dest"))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("must stay free"), "{err:#}");
        assert!(!dir.join("git.count").exists(), "git never ran");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn base64_matches_rfc() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"x-access-token:tok"), "eC1hY2Nlc3MtdG9rZW46dG9r");
    }

    #[test]
    fn token_only_for_github_https() {
        let opts = GitOptions {
            token: Some("secret".into()),
            ..Default::default()
        };
        let github = command(&opts, Some("https://github.com/a/b"));
        assert!(
            github
                .as_std()
                .get_args()
                .any(|a| a.to_string_lossy().starts_with("http.extraheader="))
        );
        let other = command(&opts, Some("https://gitlab.com/a/b"));
        assert_eq!(other.as_std().get_args().count(), 0);
    }
}
