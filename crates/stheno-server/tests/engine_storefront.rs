use axum::body::{to_bytes, Body};
use axum::http::{header, Request, StatusCode};
use std::{ffi::OsString, path::Path};
use stheno_db::{create_pool, testing::TestDb};
use stheno_product::{CreateProductInput, ProductService, UpdateProductInput};
use stheno_region::{CreateRegionInput, RegionService};
use stheno_server::TestApp;
use stheno_store::dto::UpsertBrandingInput;
use stheno_store::StoreService;
use tower::ServiceExt;

const STOREFRONT_TEST_HOST: &str = "storefront-test.example.test";
const STOREFRONT_FLAG: &str = "STHENO_ENGINE_STOREFRONT";
const STARTER_FLAG: &str = "STHENO_THEMES_INCLUDE_STARTER";
const THEMES_DIR: &str = "STHENO_THEMES_DIR";

static STOREFRONT_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Holds the process-wide env lock until the request finishes and restores the prior value
/// even if setup or an assertion unwinds.
struct StorefrontFlagGuard {
    previous: [(&'static str, Option<OsString>); 3],
    _lock: tokio::sync::MutexGuard<'static, ()>,
}

impl StorefrontFlagGuard {
    async fn set(enabled: bool, starter: bool) -> Self {
        let lock = STOREFRONT_ENV_LOCK.lock().await;
        let previous =
            [STOREFRONT_FLAG, STARTER_FLAG, THEMES_DIR].map(|name| (name, std::env::var_os(name)));
        std::env::set_var(STOREFRONT_FLAG, if enabled { "1" } else { "0" });
        std::env::set_var(STARTER_FLAG, if starter { "1" } else { "0" });
        if starter {
            let repo_themes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
            std::env::set_var(THEMES_DIR, repo_themes);
        }
        Self {
            previous,
            _lock: lock,
        }
    }
}

impl Drop for StorefrontFlagGuard {
    fn drop(&mut self) {
        for (name, previous) in &mut self.previous {
            match previous.take() {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
}

async fn register_test_host(app: &TestApp) {
    app.db()
        .execute(&format!(
            "INSERT INTO platform.tenant_domain (domain, tenant_id, is_primary) \
             VALUES ('{STOREFRONT_TEST_HOST}', '{tenant}', true)",
            tenant = TestDb::TEST_TENANT
        ))
        .await;
}

async fn seed_region(pool: &stheno_db::DbPool) {
    RegionService::new(pool.clone())
        .create_region(CreateRegionInput {
            name: "Bangladesh".to_owned(),
            currency_code: "bdt".to_owned(),
            automatic_taxes: None,
            countries: vec!["bd".to_owned()],
        })
        .await
        .expect("store region is saved");
}

fn store_request(path: &str) -> Request<Body> {
    Request::builder()
        .uri(path)
        .header(header::HOST, STOREFRONT_TEST_HOST)
        .body(Body::empty())
        .expect("request is valid")
}

#[tokio::test]
async fn renders_the_tenant_store_name() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;

    let pool = create_pool(&app.database_url, 5).expect("store pool");
    seed_region(&pool).await;
    let store_service = StoreService::new(pool);
    store_service
        .upsert_branding(UpsertBrandingInput {
            store_name: Some("Test <Store>".to_string()),
            ..Default::default()
        })
        .await
        .expect("test branding is saved");
    drop(store_service);

    let response = app
        .app
        .clone()
        .oneshot(store_request("/bd"))
        .await
        .expect("storefront request returns a response");
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read storefront HTML");
    let html = String::from_utf8(body.to_vec()).expect("HTML is UTF-8");
    let unknown = Request::builder()
        .uri("/zz")
        .header(header::HOST, STOREFRONT_TEST_HOST)
        .body(Body::empty())
        .expect("request is valid");
    let unknown_status = app.app.clone().oneshot(unknown).await.unwrap().status();

    app.teardown().await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(unknown_status, StatusCode::NOT_FOUND);
    assert!(
        content_type.starts_with("text/html"),
        "expected HTML content type, got {content_type:?}"
    );
    assert!(
        html.contains("Test &lt;Store&gt;"),
        "the tenant store name should be present and HTML-escaped: {html}"
    );
    assert!(
        !html.contains("Test <Store>"),
        "the tenant store name must not be emitted as raw HTML: {html}"
    );
}

#[tokio::test]
async fn flag_off_leaves_routes_unchanged() {
    let _flag = StorefrontFlagGuard::set(false, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;

    let response = app
        .app
        .clone()
        .oneshot(store_request("/bd"))
        .await
        .expect("storefront request returns a response");
    let status = response.status();
    app.teardown().await;

    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn starter_renders_through_the_tenant_bound_server_router() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("catalog pool");
    seed_region(&pool).await;
    let service = ProductService::new(pool);
    let product = service
        .create_product(CreateProductInput {
            title: "Mounted fixture product".to_owned(),
            ..Default::default()
        })
        .await
        .expect("create the catalog fixture");
    service
        .update_product(
            &product.id.to_string(),
            UpdateProductInput {
                status: Some("published".to_owned()),
                ..Default::default()
            },
        )
        .await
        .expect("publish the catalog fixture");
    drop(service);

    let response = app
        .app
        .clone()
        .oneshot(store_request("/bd/store"))
        .await
        .expect("the mounted storefront responds");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers()["cache-tag"]
        .to_str()
        .unwrap()
        .contains(&format!("tenant:{}:listing", TestDb::TEST_TENANT)));
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains("Mounted fixture product"), "{html}");
    assert!(
        html.contains("&#x2f;theme-assets&#x2f;starter&#x2f;"),
        "{html}"
    );
    app.teardown().await;
}
