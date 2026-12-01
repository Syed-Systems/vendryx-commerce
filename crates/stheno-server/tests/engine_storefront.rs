use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request, StatusCode};
use rust_decimal::Decimal;
use serde_json::{json, Value};
use std::{ffi::OsString, path::Path, sync::Arc};
use stheno_api_core::{Feature, Tier, TierConfig};
use stheno_db::{create_pool, tenant, testing::TestDb};
use stheno_platform::{PlatformService, SubscriptionPatch};
use stheno_pricing::{CreatePriceInput, PricingService};
use stheno_product::{CreateProductInput, CreateVariantInput, ProductService, UpdateProductInput};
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

async fn enable_buyer_accounts(app: &TestApp) {
    let pool = create_pool(&app.database_url, 5).expect("platform pool");
    PlatformService::new(pool)
        .update_subscription(
            TestDb::TEST_TENANT,
            SubscriptionPatch {
                feature_overrides: Some(json!({ "buyer_accounts": true })),
                ..Default::default()
            },
        )
        .await
        .expect("enable buyer accounts");
}

fn form_post(path: &str, form_body: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::HOST, STOREFRONT_TEST_HOST)
        .header(header::ORIGIN, format!("https://{STOREFRONT_TEST_HOST}"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder
        .body(Body::from(form_body.to_owned()))
        .expect("valid form POST")
}

fn extract_cookie_pair(response: &axum::response::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|raw| {
            let pair = raw.split(';').next()?.trim();
            pair.starts_with(&format!("{name}="))
                .then(|| raw.to_owned())
        })
}

async fn seed_priced_product(
    pool: &stheno_db::DbPool,
    handle: &str,
    title: &str,
    amount: Decimal,
) -> String {
    let product_service = ProductService::new(pool.clone());
    let product = product_service
        .create_product(CreateProductInput {
            title: title.to_owned(),
            handle: Some(handle.to_owned()),
            description: Some(format!("{title} description")),
            ..Default::default()
        })
        .await
        .expect("create product");
    let product_id = product.id.to_string();
    product_service
        .update_product(
            &product_id,
            UpdateProductInput {
                status: Some("published".to_owned()),
                ..Default::default()
            },
        )
        .await
        .expect("publish product");
    let variant = product_service
        .create_variant(CreateVariantInput {
            product_id,
            title: "Standard".to_owned(),
            sku: Some(format!("SKU-{}", handle.to_uppercase())),
            barcode: None,
            option_value_ids: Vec::new(),
        })
        .await
        .expect("create variant");
    PricingService::new(pool.clone())
        .set_variant_prices(
            &variant.id.to_string(),
            vec![CreatePriceInput {
                currency_code: "bdt".to_owned(),
                amount,
                min_quantity: None,
                max_quantity: None,
                price_list_id: None,
                rules: None,
            }],
        )
        .await
        .expect("set variant price");
    variant.id.to_string()
}

#[tokio::test]
async fn login_sets_httponly_cookie() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    enable_buyer_accounts(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;

    let reg = app
        .app
        .clone()
        .oneshot(form_post(
            "/bd/account/register",
            "email=shopper%40example.test&password=correct-horse-battery-staple&first_name=Asha&last_name=Rahman",
            None,
        ))
        .await
        .expect("register");
    assert_eq!(reg.status(), StatusCode::SEE_OTHER);

    let login = app
        .app
        .clone()
        .oneshot(form_post(
            "/bd/account/login",
            "email=shopper%40example.test&password=correct-horse-battery-staple",
            None,
        ))
        .await
        .expect("login");
    let status = login.status();
    let location = login
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let cookie = extract_cookie_pair(&login, "__Host-stheno-shopper");
    app.teardown().await;

    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(location.as_deref(), Some("/bd/account"));
    let cookie = cookie.expect("shopper cookie must be set");
    assert!(cookie.contains("HttpOnly"), "{cookie}");
    assert!(cookie.contains("Secure"), "{cookie}");
    assert!(cookie.contains("SameSite=Lax"), "{cookie}");
    assert!(cookie.contains("Path=/"), "{cookie}");
}

#[tokio::test]
async fn bad_login_does_not_reveal_account() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    enable_buyer_accounts(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;

    let _ = app
        .app
        .clone()
        .oneshot(form_post(
            "/bd/account/register",
            "email=exists%40example.test&password=right-password-123&first_name=Real&last_name=User",
            None,
        ))
        .await
        .expect("register");

    let wrong_pw = app
        .app
        .clone()
        .oneshot(form_post(
            "/bd/account/login",
            "email=exists%40example.test&password=wrong-password-999",
            None,
        ))
        .await
        .expect("wrong pw");
    let missing_email = app
        .app
        .clone()
        .oneshot(form_post(
            "/bd/account/login",
            "email=nobody%40example.test&password=wrong-password-999",
            None,
        ))
        .await
        .expect("missing email");

    let wrong_status = wrong_pw.status();
    let missing_status = missing_email.status();
    let wrong_loc = wrong_pw
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let missing_loc = missing_email
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let wrong_cookie = extract_cookie_pair(&wrong_pw, "__Host-stheno-shopper");
    let missing_cookie = extract_cookie_pair(&missing_email, "__Host-stheno-shopper");
    app.teardown().await;

    assert_eq!(wrong_status, StatusCode::SEE_OTHER);
    assert_eq!(missing_status, StatusCode::SEE_OTHER);
    assert_eq!(wrong_loc.as_deref(), Some("/bd/account?error=login"));
    assert_eq!(missing_loc.as_deref(), Some("/bd/account?error=login"));
    assert!(wrong_cookie.is_none());
    assert!(missing_cookie.is_none());
}

#[tokio::test]
async fn store_api_accepts_cookie_token() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    enable_buyer_accounts(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;

    let reg = app
        .app
        .clone()
        .oneshot(form_post(
            "/bd/account/register",
            "email=cookie-me%40example.test&password=cookie-password-123&first_name=Cook&last_name=Ie",
            None,
        ))
        .await
        .expect("register");
    let cookie_pair = extract_cookie_pair(&reg, "__Host-stheno-shopper")
        .expect("shopper cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned();

    let me = app
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/store/customers/me")
                .header(header::HOST, STOREFRONT_TEST_HOST)
                .header(header::COOKIE, cookie_pair)
                .body(Body::empty())
                .expect("me request"),
        )
        .await
        .expect("me response");
    let status = me.status();
    let json: Value =
        serde_json::from_slice(&to_bytes(me.into_body(), usize::MAX).await.expect("body"))
            .expect("json");
    app.teardown().await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json["customer"]["email"].as_str(),
        Some("cookie-me@example.test")
    );
}

#[tokio::test]
async fn bearer_header_still_works() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    enable_buyer_accounts(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;

    let reg = app
        .app
        .clone()
        .oneshot(form_post(
            "/bd/account/register",
            "email=bearer-me%40example.test&password=bearer-password-123&first_name=Bear&last_name=Er",
            None,
        ))
        .await
        .expect("register");
    let token = extract_cookie_pair(&reg, "__Host-stheno-shopper")
        .expect("cookie")
        .split(';')
        .next()
        .unwrap()
        .strip_prefix("__Host-stheno-shopper=")
        .unwrap()
        .to_owned();

    let me = app
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/store/customers/me")
                .header(header::HOST, STOREFRONT_TEST_HOST)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .expect("me request"),
        )
        .await
        .expect("me response");
    let status = me.status();
    let json: Value =
        serde_json::from_slice(&to_bytes(me.into_body(), usize::MAX).await.expect("body"))
            .expect("json");
    app.teardown().await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json["customer"]["email"].as_str(),
        Some("bearer-me@example.test")
    );
}

#[tokio::test]
async fn logout_clears_cookie() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    enable_buyer_accounts(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;

    let logout = app
        .app
        .clone()
        .oneshot(form_post(
            "/bd/account/logout",
            "",
            Some("__Host-stheno-shopper=dummy.jwt.value"),
        ))
        .await
        .expect("logout");
    let status = logout.status();
    let location = logout
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let cookie = extract_cookie_pair(&logout, "__Host-stheno-shopper");
    app.teardown().await;

    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(location.as_deref(), Some("/bd"));
    let cookie = cookie.expect("logout sets clearing cookie");
    assert!(cookie.contains("Max-Age=0"), "{cookie}");
}

#[tokio::test]
async fn cross_origin_post_is_rejected() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    enable_buyer_accounts(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;

    let cross_origin = app
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/bd/account/login")
                .header(header::HOST, STOREFRONT_TEST_HOST)
                .header(header::ORIGIN, "https://evil.example.net")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("email=a%40b.com&password=pw"))
                .expect("cross origin"),
        )
        .await
        .expect("response");
    let missing_origin_and_referer = app
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/bd/cart/add")
                .header(header::HOST, STOREFRONT_TEST_HOST)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("variant_id=var_1&quantity=1"))
                .expect("missing origin"),
        )
        .await
        .expect("response");

    let cross_status = cross_origin.status();
    let missing_status = missing_origin_and_referer.status();
    app.teardown().await;

    assert_eq!(cross_status, StatusCode::FORBIDDEN);
    assert_eq!(missing_status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn add_to_cart_creates_cart_and_sets_cookie() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;
    let variant_id =
        seed_priced_product(&pool, "brass-kettle", "Brass Kettle", Decimal::new(450, 0)).await;

    let res = app
        .app
        .clone()
        .oneshot(form_post(
            "/bd/cart/add",
            &format!("variant_id={variant_id}&quantity=2"),
            None,
        ))
        .await
        .expect("add to cart");
    let status = res.status();
    let location = res
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let cookie = extract_cookie_pair(&res, "__Host-stheno-cart");
    app.teardown().await;

    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(location.as_deref(), Some("/bd/cart"));
    let cookie = cookie.expect("cart cookie set");
    assert!(cookie.contains("HttpOnly"), "{cookie}");
    assert!(cookie.contains("Max-Age=2592000"), "{cookie}");
}

#[tokio::test]
async fn update_and_remove_line() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;
    let variant_id = seed_priced_product(&pool, "clay-mug", "Clay Mug", Decimal::new(300, 0)).await;

    let mut add_req = form_post(
        "/bd/cart/add",
        &format!("variant_id={variant_id}&quantity=1"),
        None,
    );
    add_req.headers_mut().insert(
        header::ACCEPT,
        axum::http::HeaderValue::from_static("application/json"),
    );
    let add_res = app.app.clone().oneshot(add_req).await.expect("add");
    assert_eq!(add_res.status(), StatusCode::OK);
    let cookie_pair = extract_cookie_pair(&add_res, "__Host-stheno-cart")
        .expect("cart cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let add_json: Value =
        serde_json::from_slice(&to_bytes(add_res.into_body(), usize::MAX).await.unwrap()).unwrap();
    let line_id = add_json["cart"]["items"][0]["id"]
        .as_str()
        .expect("line id")
        .to_owned();

    let mut upd_req = form_post(
        "/bd/cart/update",
        &format!("line_id={line_id}&quantity=3"),
        Some(&cookie_pair),
    );
    upd_req.headers_mut().insert(
        header::ACCEPT,
        axum::http::HeaderValue::from_static("application/json"),
    );
    let upd_res = app.app.clone().oneshot(upd_req).await.expect("update");
    assert_eq!(upd_res.status(), StatusCode::OK);
    let upd_json: Value =
        serde_json::from_slice(&to_bytes(upd_res.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(upd_json["cart"]["items"][0]["quantity"].as_i64(), Some(3));

    let mut rem_req = form_post(
        "/bd/cart/remove",
        &format!("line_id={line_id}"),
        Some(&cookie_pair),
    );
    rem_req.headers_mut().insert(
        header::ACCEPT,
        axum::http::HeaderValue::from_static("application/json"),
    );
    let rem_res = app.app.clone().oneshot(rem_req).await.expect("remove");
    assert_eq!(rem_res.status(), StatusCode::OK);
    let rem_json: Value =
        serde_json::from_slice(&to_bytes(rem_res.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(rem_json["cart"]["items"].as_array().map(Vec::len), Some(0));

    app.teardown().await;
}

#[tokio::test]
async fn cart_page_is_no_store() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;

    let res = app
        .app
        .clone()
        .oneshot(store_request("/bd/cart"))
        .await
        .expect("cart page");
    let status = res.status();
    let cache_control = res
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let cache_tag = res.headers().get("cache-tag").cloned();
    app.teardown().await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache_control.as_deref(), Some("private, no-store"));
    assert!(cache_tag.is_none());
}

#[tokio::test]
async fn cart_count_endpoint() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;
    let variant_id =
        seed_priced_product(&pool, "linen-tote", "Linen Tote", Decimal::new(200, 0)).await;

    let empty_count = app
        .app
        .clone()
        .oneshot(store_request("/_sf/cart-count"))
        .await
        .expect("empty count");
    assert_eq!(empty_count.status(), StatusCode::OK);
    assert_eq!(
        empty_count
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("private, no-store")
    );
    assert!(empty_count.headers().get("cache-tag").is_none());
    let empty_json: Value =
        serde_json::from_slice(&to_bytes(empty_count.into_body(), usize::MAX).await.unwrap())
            .unwrap();
    assert_eq!(empty_json["count"].as_i64(), Some(0));

    let add_res = app
        .app
        .clone()
        .oneshot(form_post(
            "/bd/cart/add",
            &format!("variant_id={variant_id}&quantity=4"),
            None,
        ))
        .await
        .expect("add");
    let cookie_pair = extract_cookie_pair(&add_res, "__Host-stheno-cart")
        .expect("cart cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned();

    let filled_count = app
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/_sf/cart-count")
                .header(header::HOST, STOREFRONT_TEST_HOST)
                .header(header::COOKIE, cookie_pair)
                .body(Body::empty())
                .expect("filled count"),
        )
        .await
        .expect("filled count response");
    assert_eq!(filled_count.status(), StatusCode::OK);
    let filled_json: Value = serde_json::from_slice(
        &to_bytes(filled_count.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    app.teardown().await;

    assert_eq!(filled_json["count"].as_i64(), Some(4));
}

#[tokio::test]
async fn json_accept_returns_cart() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;
    let variant_id =
        seed_priced_product(&pool, "json-tray", "Json Tray", Decimal::new(150, 0)).await;

    let mut req = form_post(
        "/bd/cart/add",
        &format!("variant_id={variant_id}&quantity=2"),
        None,
    );
    req.headers_mut().insert(
        header::ACCEPT,
        axum::http::HeaderValue::from_static("application/json"),
    );
    let res = app.app.clone().oneshot(req).await.expect("json add");
    let status = res.status();
    let json: Value =
        serde_json::from_slice(&to_bytes(res.into_body(), usize::MAX).await.unwrap()).unwrap();
    app.teardown().await;

    assert_eq!(status, StatusCode::OK);
    assert!(json["cart"]["id"].as_str().is_some(), "{json}");
    assert_eq!(json["cart"]["items"][0]["quantity"].as_i64(), Some(2));
}

#[tokio::test]
async fn totals_come_from_store_api() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;
    let variant_id = seed_priced_product(&pool, "oak-bowl", "Oak Bowl", Decimal::new(650, 0)).await;

    let mut add_req = form_post(
        "/bd/cart/add",
        &format!("variant_id={variant_id}&quantity=2"),
        None,
    );
    add_req.headers_mut().insert(
        header::ACCEPT,
        axum::http::HeaderValue::from_static("application/json"),
    );
    let add_res = app.app.clone().oneshot(add_req).await.expect("add");
    let cookie_pair = extract_cookie_pair(&add_res, "__Host-stheno-cart")
        .expect("cart cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let cart_id =
        serde_json::from_slice::<Value>(&to_bytes(add_res.into_body(), usize::MAX).await.unwrap())
            .unwrap()["cart"]["id"]
            .as_str()
            .unwrap()
            .to_owned();

    let api_cart_res = app
        .app
        .clone()
        .oneshot(store_request(&format!("/store/carts/{cart_id}")))
        .await
        .expect("store api cart");
    let api_cart_json: Value = serde_json::from_slice(
        &to_bytes(api_cart_res.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    let expected_total = api_cart_json["cart"]["total"].to_string();

    let page_res = app
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/bd/cart")
                .header(header::HOST, STOREFRONT_TEST_HOST)
                .header(header::COOKIE, cookie_pair)
                .body(Body::empty())
                .expect("cart html"),
        )
        .await
        .expect("cart page");
    let html = String::from_utf8(
        to_bytes(page_res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    app.teardown().await;

    assert!(
        expected_total.contains("1300"),
        "unexpected api total: {expected_total}"
    );
    assert!(html.contains("data-cart-total"), "{html}");
    assert!(
        html.contains("1,300"),
        "expected rendered Store API total in HTML: {html}"
    );
}

#[tokio::test]
async fn product_page_has_canonical_and_og() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;
    seed_priced_product(
        &pool,
        "canonical-lamp",
        "Canonical Lamp",
        Decimal::new(1200, 0),
    )
    .await;

    let res = app
        .app
        .clone()
        .oneshot(store_request("/bd/products/canonical-lamp?ref=ignored"))
        .await
        .expect("product page");
    let status = res.status();
    let html = String::from_utf8(
        to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    app.teardown().await;

    assert_eq!(status, StatusCode::OK);
    let normalized = html.replace("&#x2f;", "/");
    let expected_canonical = format!("https://{STOREFRONT_TEST_HOST}/bd/products/canonical-lamp");
    assert!(
        normalized.contains(&format!(
            "<link rel=\"canonical\" href=\"{expected_canonical}\">"
        )),
        "{html}"
    );
    assert!(
        normalized.contains("<meta property=\"og:title\" content=\"Canonical Lamp\">"),
        "{html}"
    );
    assert!(
        normalized.contains(&format!(
            "<meta property=\"og:url\" content=\"{expected_canonical}\">"
        )),
        "{html}"
    );
    assert!(!normalized.contains("ref=ignored"), "{html}");
}

#[tokio::test]
async fn product_json_ld_uses_engine_price() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;
    seed_priced_product(&pool, "jsonld-vase", "JSONLD Vase", Decimal::new(750, 0)).await;

    let res = app
        .app
        .clone()
        .oneshot(store_request("/bd/products/jsonld-vase"))
        .await
        .expect("product page");
    let html = String::from_utf8(
        to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    app.teardown().await;

    let marker = "<script type=\"application/ld+json\">";
    let start = html.find(marker).expect("json-ld block present") + marker.len();
    let end = html[start..].find("</script>").expect("closing script tag") + start;
    let ld: Value = serde_json::from_str(&html[start..end]).expect("valid JSON-LD");
    assert_eq!(ld["@type"].as_str(), Some("Product"));
    assert_eq!(ld["name"].as_str(), Some("JSONLD Vase"));
    assert_eq!(ld["offers"]["price"].as_str(), Some("750"));
    assert_eq!(ld["offers"]["priceCurrency"].as_str(), Some("BDT"));
}

#[tokio::test]
async fn sitemap_lists_published_products_only() {
    let _flag = StorefrontFlagGuard::set(true, true).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;
    let pool = create_pool(&app.database_url, 5).expect("pool");
    seed_region(&pool).await;
    seed_priced_product(&pool, "live-plate", "Live Plate", Decimal::new(400, 0)).await;
    ProductService::new(pool.clone())
        .create_product(CreateProductInput {
            title: "Secret Draft".to_owned(),
            handle: Some("secret-draft".to_owned()),
            ..Default::default()
        })
        .await
        .expect("create draft product");
    let store_service = StoreService::new(pool);
    store_service
        .create_store_page(CreateStorePageInput {
            handle: "shipping".to_owned(),
            title: "Shipping".to_owned(),
            body: "<p>Shipping details</p>".to_owned(),
            published: Some(true),
        })
        .await
        .expect("published store page");
    store_service
        .create_store_page(CreateStorePageInput {
            handle: "hidden-policy".to_owned(),
            title: "Hidden".to_owned(),
            body: "<p>Hidden</p>".to_owned(),
            published: Some(false),
        })
        .await
        .expect("unpublished store page");

    let res = app
        .app
        .clone()
        .oneshot(store_request("/sitemap.xml"))
        .await
        .expect("sitemap.xml");
    let status = res.status();
    let cache_control = res
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let cache_tag = res
        .headers()
        .get("cache-tag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let xml = String::from_utf8(
        to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    app.teardown().await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache_control.as_deref(), Some("public, s-maxage=3600"));
    assert!(cache_tag.unwrap_or_default().contains("listing"));
    assert!(xml.contains("/bd/products/live-plate"), "{xml}");
    assert!(xml.contains("/bd/policies/shipping"), "{xml}");
    assert!(!xml.contains("secret-draft"), "{xml}");
    assert!(!xml.contains("hidden-policy"), "{xml}");
}

#[tokio::test]
async fn robots_disallows_private_paths() {
    let _flag = StorefrontFlagGuard::set(true, false).await;
    let app = TestApp::spawn().await;
    register_test_host(&app).await;

    let res = app
        .app
        .clone()
        .oneshot(store_request("/robots.txt"))
        .await
        .expect("robots.txt");
    let status = res.status();
    let txt = String::from_utf8(
        to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    app.teardown().await;

    assert_eq!(status, StatusCode::OK);
    assert!(txt.contains("Disallow: /*/checkout"), "{txt}");
    assert!(txt.contains("Disallow: /*/account"), "{txt}");
    assert!(txt.contains("Disallow: /*/cart"), "{txt}");
    assert!(txt.contains("Disallow: /_sf/"), "{txt}");
    assert!(txt.contains("Sitemap:"), "{txt}");
}
