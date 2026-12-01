use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Extension, Router,
};
use serde_json::{json, Value};
use stheno_api_admin::store_pages::{admin_store_page_routes, page_cache_tag};
use stheno_auth::JwtClaims;
use stheno_db::{create_pool, testing::TestDb, DbPool};
use stheno_store::{theme_purge, StoreService};
use stheno_user::{CreateUserInput, UserService};
use tower::ServiceExt;

async fn app(role: &str) -> (TestDb, DbPool, Router) {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("pool");
    let users = Arc::new(UserService::new(pool.clone()));
    let user = users
        .create_user(CreateUserInput {
            email: "store-pages-fixture@example.test".to_owned(),
            first_name: None,
            last_name: None,
            avatar_url: None,
            role: Some(role.to_owned()),
            metadata: None,
        })
        .await
        .expect("create user");
    let router = admin_store_page_routes(Arc::new(StoreService::new(pool.clone())), pool.clone())
        .layer(Extension(users))
        .layer(Extension(JwtClaims {
            sub: "store-pages-fixture".to_owned(),
            actor_id: Some(user.id.to_string()),
            actor_type: Some("user".to_owned()),
            token_version: 1,
            exp: 0,
            iat: 0,
            jti: "store-pages-fixture".to_owned(),
        }));
    (db, pool, router)
}

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    input: Option<Value>,
) -> (StatusCode, Value) {
    let body = match input {
        Some(value) => Body::from(value.to_string()),
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(body)
                .expect("request"),
        )
        .await
        .expect("response");
    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, 1024 * 1024).await.expect("bytes");
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (parts.status, json)
}

#[tokio::test]
async fn saving_purges_page_tag() {
    let (db, pool, app) = app("owner").await;

    assert_eq!(
        page_cache_tag(TestDb::TEST_TENANT, "about"),
        format!("tenant:{}:page:about", TestDb::TEST_TENANT)
    );

    let (status, created) = request(
        &app,
        "POST",
        "/admin/store-pages",
        Some(json!({
            "handle": "about",
            "title": "About Us",
            "body": "<p><strong>Our</strong> story.</p>",
            "published": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["store_page"]["id"]
        .as_str()
        .expect("id string")
        .to_owned();
    assert!(id.starts_with("spage_"));

    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 1);
    let claim = theme_purge::claim(&pool)
        .await
        .expect("claim")
        .expect("purge queued on create");
    assert_eq!(claim.tenant_id, TestDb::TEST_TENANT);
    claim.complete(&pool).await.expect("complete claim");
    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 0);

    let (status, updated) = request(
        &app,
        "POST",
        &format!("/admin/store-pages/{id}"),
        Some(json!({
            "title": "About Our Store",
            "body": "<p>Updated <a href=\"/policies/privacy\">privacy</a>.</p>"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["store_page"]["title"], "About Our Store");

    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 1);
    let update_claim = theme_purge::claim(&pool)
        .await
        .expect("claim")
        .expect("purge queued on update");
    assert_eq!(update_claim.tenant_id, TestDb::TEST_TENANT);
    update_claim
        .complete(&pool)
        .await
        .expect("complete update claim");

    let (status, list) = request(&app, "GET", "/admin/store-pages", None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["count"], 1);
    assert_eq!(list["store_pages"][0]["handle"], "about");

    let (status, fetched) = request(&app, "GET", &format!("/admin/store-pages/{id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{fetched}");
    assert_eq!(fetched["store_page"]["id"], id);

    let (status, deleted) =
        request(&app, "DELETE", &format!("/admin/store-pages/{id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(deleted["deleted"], true);
    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 1);

    let (status, after_delete) =
        request(&app, "GET", &format!("/admin/store-pages/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{after_delete}");

    drop(app);
    drop(pool);
    db.drop().await;
}

#[tokio::test]
async fn staff_without_branding_permission_gets_403() {
    let (db, pool, app) = app("member").await;

    let (status, body) = request(
        &app,
        "POST",
        "/admin/store-pages",
        Some(json!({
            "handle": "about",
            "title": "About",
            "body": "<p>Text</p>",
            "published": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(db.count("SELECT count(*) FROM store.store_page").await, 0);
    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 0);

    drop(app);
    drop(pool);
    db.drop().await;
}

#[tokio::test]
async fn invalid_richtext_and_enqueue_failure_do_not_persist() {
    let (db, pool, app) = app("admin").await;

    let (status, bad) = request(
        &app,
        "POST",
        "/admin/store-pages",
        Some(json!({
            "handle": "about",
            "title": "About",
            "body": "<script>alert(1)</script>",
            "published": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    assert_eq!(db.count("SELECT count(*) FROM store.store_page").await, 0);
    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 0);

    db.execute(
        "ALTER TABLE store.theme_purge ADD CONSTRAINT fixture_force_enqueue_failure CHECK (false) NOT VALID",
    )
    .await;
    let (status, err) = request(
        &app,
        "POST",
        "/admin/store-pages",
        Some(json!({
            "handle": "about",
            "title": "About",
            "body": "<p>Valid copy</p>",
            "published": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{err}");
    assert_eq!(db.count("SELECT count(*) FROM store.store_page").await, 0);

    drop(app);
    drop(pool);
    db.drop().await;
}
