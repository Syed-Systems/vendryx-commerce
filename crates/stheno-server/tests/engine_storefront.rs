use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request, StatusCode};
use serde_json::{json, Value};
use std::{ffi::OsString, path::Path, sync::Arc};
use stheno_api_core::{Feature, Tier, TierConfig};
use stheno_db::{create_pool, tenant, testing::TestDb};
use stheno_product::{CreateProductInput, ProductService, UpdateProductInput};
use stheno_region::{CreateRegionInput, RegionService};
use stheno_server::TestApp;
use stheno_store::dto::{CreateStorePageInput, UpsertBrandingInput};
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

#[tokio::test]
async fn root_redirects_to_ip_country() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("region pool");
    let regions = RegionService::new(pool);
    regions
        .create_region(CreateRegionInput {
            name: "Bangladesh".to_owned(),
            currency_code: "bdt".to_owned(),
            automatic_taxes: None,
            countries: vec!["bd".to_owned()],
        })
        .await
        .expect("bd region");
    regions
        .create_region(CreateRegionInput {
            name: "United States".to_owned(),
            currency_code: "usd".to_owned(),
            automatic_taxes: None,
            countries: vec!["us".to_owned()],
        })
        .await
        .expect("us region");

    let response = app
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, STOREFRONT_TEST_HOST)
                .header("CF-IPCountry", "US")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("root redirect response");
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    app.teardown().await;

    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(location.as_deref(), Some("/us"));
}

#[tokio::test]
async fn root_redirects_to_first_region_without_ip_header() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("region pool");
    seed_region(&pool).await;

    let response = app
        .app
        .clone()
        .oneshot(store_request("/"))
        .await
        .expect("root redirect response");
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    app.teardown().await;

    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(location.as_deref(), Some("/bd"));
}

#[tokio::test]
async fn unknown_country_is_404() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("region pool");
    seed_region(&pool).await;

    let unknown_country = app
        .app
        .clone()
        .oneshot(store_request("/zz"))
        .await
        .expect("unknown country response");
    let file_segment = app
        .app
        .clone()
        .oneshot(store_request("/favicon.ico"))
        .await
        .expect("file segment response");
    let unknown_status = unknown_country.status();
    let file_status = file_segment.status();
    app.teardown().await;

    assert_eq!(unknown_status, StatusCode::NOT_FOUND);
    assert_eq!(file_status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn no_regions_is_503() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;

    let response = app
        .app
        .clone()
        .oneshot(store_request("/"))
        .await
        .expect("root response when no regions exist");
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    app.teardown().await;

    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.is_empty(), "expected empty body, got {body:?}");
}

#[tokio::test]
async fn internal_client_matches_http_for_regions() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("region pool");
    seed_region(&pool).await;

    let http_response = app
        .app
        .clone()
        .oneshot(store_request("/store/regions"))
        .await
        .expect("http /store/regions");
    let http_status = http_response.status();
    let http_json: Value = serde_json::from_slice(
        &to_bytes(http_response.into_body(), usize::MAX)
            .await
            .expect("http body"),
    )
    .expect("http json");

    let internal_response = tenant::scope(TestDb::TEST_TENANT.to_owned(), async {
        app.store_api
            .call(Method::GET, "/store/regions", None, None)
            .await
    })
    .await
    .expect("internal /store/regions");

    app.teardown().await;

    assert_eq!(http_status, StatusCode::OK);
    assert_eq!(internal_response.status, StatusCode::OK);
    assert_eq!(internal_response.body, http_json);
}

#[tokio::test]
async fn internal_client_passes_bearer_token() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;

    let mut buyer_entitlements = TierConfig::from_toml(include_str!("../../../config/tiers.toml"))
        .expect("tier config")
        .resolve(Tier::Pro, &Default::default())
        .expect("pro entitlements");
    buyer_entitlements.set_feature(Feature::BuyerAccounts, true);
    let buyer_entitlements = Arc::new(buyer_entitlements);

    let (unauth_status, auth_status, customer_email) =
        tenant::scope(TestDb::TEST_TENANT.to_owned(), async {
            let unauth = app
                .store_api
                .call_with_entitlements(
                    Method::GET,
                    "/store/customers/me",
                    None,
                    None,
                    &buyer_entitlements,
                )
                .await
                .expect("unauthenticated call");

            let email = "buyer-internal@example.test";
            let password = "correct-horse-battery-staple";
            let reg = app
                .store_api
                .call_with_entitlements(
                    Method::POST,
                    "/auth/customer/emailpass/register",
                    Some(json!({ "email": email, "password": password })),
                    None,
                    &buyer_entitlements,
                )
                .await
                .expect("register customer identity");
            assert_eq!(reg.status, StatusCode::OK, "register: {}", reg.body);
            let reg_token = reg.body["token"].as_str().expect("register token");

            let created = app
                .store_api
                .call_with_entitlements(
                    Method::POST,
                    "/store/customers",
                    Some(json!({ "first_name": "Internal", "last_name": "Buyer" })),
                    Some(reg_token),
                    &buyer_entitlements,
                )
                .await
                .expect("create customer record");
            assert_eq!(
                created.status,
                StatusCode::OK,
                "create customer: {}",
                created.body
            );

            let login = app
                .store_api
                .call_with_entitlements(
                    Method::POST,
                    "/auth/customer/emailpass",
                    Some(json!({ "email": email, "password": password })),
                    None,
                    &buyer_entitlements,
                )
                .await
                .expect("re-authenticate after customer binding");
            assert_eq!(login.status, StatusCode::OK, "login: {}", login.body);
            let actor_token = login.body["token"].as_str().expect("actor token");

            let authed = app
                .store_api
                .call_with_entitlements(
                    Method::GET,
                    "/store/customers/me",
                    None,
                    Some(actor_token),
                    &buyer_entitlements,
                )
                .await
                .expect("authenticated /store/customers/me");

            let got_email = authed.body["customer"]["email"].as_str().map(str::to_owned);
            (unauth.status, authed.status, got_email)
        })
        .await;

    app.teardown().await;

    assert_eq!(unauth_status, StatusCode::UNAUTHORIZED);
    assert_eq!(auth_status, StatusCode::OK);
    assert_eq!(
        customer_email.as_deref(),
        Some("buyer-internal@example.test")
    );
}

#[tokio::test]
async fn store_page_renders_when_published_and_404_when_unpublished() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("store pool");
    seed_region(&pool).await;
    let store_service = StoreService::new(pool);

    store_service
        .create_store_page(CreateStorePageInput {
            handle: "privacy-policy".to_owned(),
            title: "Privacy Policy".to_owned(),
            body: "<p>Draft policy</p>".to_owned(),
            published: Some(false),
        })
        .await
        .expect("create draft policy page");

    let draft_res = app
        .app
        .clone()
        .oneshot(store_request("/bd/policies/privacy-policy"))
        .await
        .expect("draft policy response");
    assert_eq!(draft_res.status(), StatusCode::NOT_FOUND);

    store_service
        .create_store_page(CreateStorePageInput {
            handle: "about".to_owned(),
            title: "About Our House".to_owned(),
            body: "<p>Crafted with <strong>care</strong> and <a href=\"https://example.test\">purpose</a>.</p>"
                .to_owned(),
            published: Some(true),
        })
        .await
        .expect("create published about page");

    let about_res = app
        .app
        .clone()
        .oneshot(store_request("/bd/about"))
        .await
        .expect("published about response");
    let status = about_res.status();
    let cache_tag = about_res
        .headers()
        .get("cache-tag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .unwrap_or_default();
    let html = String::from_utf8(
        to_bytes(about_res.into_body(), usize::MAX)
            .await
            .expect("about body")
            .to_vec(),
    )
    .expect("utf8");

    app.teardown().await;

    assert_eq!(status, StatusCode::OK);
    assert!(
        cache_tag.contains(&format!("tenant:{}:page:about", TestDb::TEST_TENANT)),
        "expected page cache tag, got {cache_tag:?}"
    );
    assert!(html.contains("About Our House"), "{html}");
    assert!(
        html.contains("<p>Crafted with <strong>care</strong> and <a href=\"https://example.test\">purpose</a>.</p>"),
        "{html}"
    );
}
