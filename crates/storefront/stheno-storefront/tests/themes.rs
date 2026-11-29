use axum::{
    body::Body,
    http::{Request, StatusCode},
    response::Response,
};
use serde_json::{json, Value};
use std::{
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use stheno_storefront::{assets, themes::ThemeRegistry};
use tower::ServiceExt;

const MANIFEST_FIXTURE: &str = include_str!("fixtures/section-2-2-example.json");
const STARTER_ENV: &str = "STHENO_THEMES_INCLUDE_STARTER";
static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(0);
static STARTER_ENV_LOCK: Mutex<()> = Mutex::new(());

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = env::temp_dir().join(format!(
            "stheno-storefront-themes-{}-{}",
            std::process::id(),
            NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("temporary theme root can be created");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct StarterEnvGuard(Option<OsString>);

impl StarterEnvGuard {
    fn set(include: bool) -> Self {
        let previous = env::var_os(STARTER_ENV);
        if include {
            env::set_var(STARTER_ENV, "1");
        } else {
            env::remove_var(STARTER_ENV);
        }
        Self(previous)
    }
}

impl Drop for StarterEnvGuard {
    fn drop(&mut self) {
        match self.0.take() {
            Some(value) => env::set_var(STARTER_ENV, value),
            None => env::remove_var(STARTER_ENV),
        }
    }
}

fn load_registry(root: &Path, include_starter: bool) -> ThemeRegistry {
    let _lock = STARTER_ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _restore = StarterEnvGuard::set(include_starter);
    ThemeRegistry::load(root)
}

fn manifest_json(id: &str) -> String {
    let mut manifest: Value =
        serde_json::from_str(MANIFEST_FIXTURE).expect("manifest fixture is valid JSON");
    manifest["id"] = json!(id);
    serde_json::to_string(&manifest).expect("manifest fixture serializes")
}

fn write_theme(root: &Path, folder: &str, id: &str, assets: &[(&str, &[u8])]) {
    let directory = root.join(folder);
    fs::create_dir_all(directory.join("assets")).expect("theme asset directory can be created");
    fs::write(directory.join("theme.json"), manifest_json(id))
        .expect("theme manifest can be written");
    for (path, contents) in assets {
        let asset = directory.join("assets").join(path);
        fs::create_dir_all(asset.parent().expect("asset has a parent"))
            .expect("nested asset directory can be created");
        fs::write(asset, contents).expect("theme asset can be written");
    }
}

async fn get(registry: Arc<ThemeRegistry>, uri: &str) -> Response {
    assets::asset_router(registry)
        .oneshot(
            Request::builder()
                .uri(uri)
                .body(Body::empty())
                .expect("asset request builds"),
        )
        .await
        .expect("router returns a response")
}

#[test]
fn invalid_theme_is_skipped_not_fatal() {
    let root = TempDir::new();
    write_theme(root.path(), "valid-theme", "valid-theme", &[]);
    let invalid = root.path().join("invalid-theme");
    fs::create_dir_all(&invalid).expect("invalid theme directory can be created");
    fs::write(invalid.join("theme.json"), "{").expect("invalid manifest can be written");

    let registry = load_registry(root.path(), false);

    assert!(registry.get("valid-theme").is_some());
    assert!(registry.get("invalid-theme").is_none());
    assert_eq!(registry.ids(), vec!["valid-theme"]);
}

#[test]
fn asset_url_changes_when_content_changes() {
    let root = TempDir::new();
    write_theme(
        root.path(),
        "sample-theme",
        "sample-theme",
        &[("theme.css", b"body{}")],
    );
    let registry = load_registry(root.path(), false);
    let theme = registry.get("sample-theme").expect("theme loaded");
    let original = theme.asset_url("theme.css").expect("asset URL exists");

    fs::write(
        theme.directory().join("assets/theme.css"),
        b"body{color:red}",
    )
    .expect("asset content can be changed");
    let updated = theme
        .asset_url("theme.css")
        .expect("updated asset URL exists");

    assert_ne!(original, updated);
    assert!(original.starts_with("/theme-assets/sample-theme/"));
}

#[tokio::test]
async fn path_traversal_is_404() {
    let root = TempDir::new();
    write_theme(
        root.path(),
        "sample-theme",
        "sample-theme",
        &[("theme.css", b"body{}")],
    );
    let registry = Arc::new(load_registry(root.path(), false));
    let url = registry
        .get("sample-theme")
        .expect("theme loaded")
        .asset_url("theme.css")
        .expect("asset URL exists");
    let hash = url.split('/').nth(3).expect("URL has hash segment");
    let traversal = format!("/theme-assets/sample-theme/{hash}/../theme.json");
    let encoded_backslash = format!("/theme-assets/sample-theme/{hash}/assets%5Ctheme.css");

    assert_eq!(
        get(Arc::clone(&registry), &traversal).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(registry, &encoded_backslash).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn assets_are_immutable_cached() {
    let root = TempDir::new();
    write_theme(
        root.path(),
        "sample-theme",
        "sample-theme",
        &[("theme.css", b"body{}")],
    );
    let registry = Arc::new(load_registry(root.path(), false));
    let url = registry
        .get("sample-theme")
        .expect("theme loaded")
        .asset_url("theme.css")
        .expect("asset URL exists");
    let response = get(Arc::clone(&registry), &url).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get("cache-control").unwrap(),
        "public, max-age=31536000, immutable"
    );
    assert_eq!(
        response.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );

    let hash_start = url
        .find("/theme-assets/sample-theme/")
        .expect("canonical URL has a theme segment")
        + "/theme-assets/sample-theme/".len();
    let hash_end = url[hash_start..]
        .find('/')
        .map(|offset| hash_start + offset)
        .expect("URL has an asset path");
    let hash = &url[hash_start..hash_end];
    let replacement = if hash.starts_with('0') { '1' } else { '0' };
    let wrong_hash = format!("{replacement}{}", &hash[1..]);
    let wrong_url = url.replacen(hash, &wrong_hash, 1);

    assert_eq!(
        get(registry, &wrong_url).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn svg_is_sandboxed_and_html_is_not_served() {
    let root = TempDir::new();
    write_theme(
        root.path(),
        "sample-theme",
        "sample-theme",
        &[
            (
                "mark.svg",
                b"<svg xmlns='http://www.w3.org/2000/svg'></svg>",
            ),
            ("payload.html", b"<script>alert(1)</script>"),
        ],
    );
    let registry = Arc::new(load_registry(root.path(), false));
    let svg_url = registry
        .get("sample-theme")
        .expect("theme loaded")
        .asset_url("mark.svg")
        .expect("SVG URL exists");
    let svg = get(Arc::clone(&registry), &svg_url).await;

    assert_eq!(svg.status(), StatusCode::OK);
    assert!(svg
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap()
        .contains("sandbox"));
    assert!(registry
        .get("sample-theme")
        .expect("theme loaded")
        .asset_url("payload.html")
        .is_none());
    assert_eq!(
        get(
            registry,
            "/theme-assets/sample-theme/000000000000/payload.html"
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn symlink_escape_is_404() {
    let root = TempDir::new();
    let outside = TempDir::new();
    write_theme(root.path(), "sample-theme", "sample-theme", &[]);
    let external_file = outside.path().join("external.css");
    fs::write(&external_file, b"body{}").expect("external asset can be written");
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        &external_file,
        root.path().join("sample-theme/assets/escape.css"),
    )
    .expect("test symlink can be created");

    let registry = Arc::new(load_registry(root.path(), false));
    let theme = registry.get("sample-theme").expect("theme loaded");
    assert!(theme.asset_url("escape.css").is_none());
    assert_eq!(
        get(
            registry,
            "/theme-assets/sample-theme/000000000000/escape.css"
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn starter_theme_is_opt_in_and_uses_its_canonical_asset_id() {
    let root = TempDir::new();
    write_theme(
        root.path(),
        "_starter",
        "starter",
        &[("theme.css", b"body{}")],
    );

    let excluded = load_registry(root.path(), false);
    assert!(excluded.get("_starter").is_none());
    let registry = Arc::new(load_registry(root.path(), true));
    let theme = registry
        .get("_starter")
        .expect("opted-in starter alias exists");
    assert_eq!(theme.id(), "starter");
    assert_eq!(registry.ids(), vec!["starter"]);

    let url = theme
        .asset_url("theme.css")
        .expect("starter asset URL exists");
    assert!(url.starts_with("/theme-assets/starter/"));
    assert_eq!(get(registry, &url).await.status(), StatusCode::OK);
}

#[test]
fn registry_ids_are_sorted_and_duplicate_manifest_ids_are_skipped() {
    let root = TempDir::new();
    write_theme(root.path(), "a-folder", "alpha-theme", &[]);
    write_theme(root.path(), "b-folder", "alpha-theme", &[]);
    write_theme(root.path(), "z-folder", "zeta-theme", &[]);

    let registry = load_registry(root.path(), false);

    assert!(registry.get("alpha-theme").is_none());
    assert_eq!(registry.ids(), vec!["zeta-theme"]);
}
