use std::{fs, path::PathBuf, sync::Arc};

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Extension, Router,
};
use serde_json::{json, Value};
use stheno_api_admin::appearance::admin_appearance_routes;
use stheno_api_core::entitlements::{Tier, TierConfig};
use stheno_auth::JwtClaims;
use stheno_db::{create_pool, tenant, testing::TestDb, DbPool};
use stheno_store::{theme_purge, StoreService};
use stheno_storefront::loaders::LoaderContext;
use stheno_storefront::themes::ThemeRegistry;
use stheno_user::{CreateUserInput, UserService};
use tower::ServiceExt;

struct TestThemes(PathBuf);

impl TestThemes {
    fn load() -> (Self, ThemeRegistry) {
        let root = std::env::temp_dir().join(format!("appearance-{}", ulid::Ulid::new()));
        let theme = root.join("fixture");
        fs::create_dir_all(&theme).unwrap();
        fs::write(
            theme.join("theme.json"),
            json!({
                "schema_version": 1,
                "id": "fixture",
                "name": "Fixture",
                "tokens": [
                    {"type":"color","id":"canvas","label":"Canvas","default":"#FFFFFF"},
                    {"type":"range","id":"radius","label":"Radius","min":0,"max":16,"default":4,"unit":"px"},
                    {"type":"select","id":"style","label":"Style","options":["soft","square"],"default":"soft"},
                    {"type":"url","id":"link","label":"Link","default":"/about"},
                    {"type":"text","id":"caption","label":"Caption","max_length":5,"default":"Shop"}
                ],
                "sections": {}
            })
            .to_string(),
        )
        .unwrap();
        fs::create_dir_all(theme.join("templates")).unwrap();
        fs::create_dir_all(theme.join("assets")).unwrap();
        fs::write(
            theme.join("assets/theme.css"),
            "body { background: var(--theme-canvas); }",
        )
        .unwrap();
        fs::write(theme.join("templates/index.html.j2"),
            r#"<!doctype html><html><head><link rel="stylesheet" href="{{ 'theme.css' | asset_url }}"><style>{{ theme_styles }}</style></head><body>{{ settings.caption }}</body></html>"#).unwrap();
        let registry = ThemeRegistry::load(&root);
        assert_eq!(registry.ids(), vec!["fixture"]);
        (Self(root), registry)
    }
}

impl Drop for TestThemes {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn app(role: &str) -> (TestDb, DbPool, Router, TestThemes) {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).unwrap();
    let users = Arc::new(UserService::new(pool.clone()));
    let user = users
        .create_user(CreateUserInput {
            email: "appearance-fixture@example.test".to_owned(),
            first_name: None,
            last_name: None,
            avatar_url: None,
            role: Some(role.to_owned()),
            metadata: None,
        })
        .await
        .unwrap();
    let (themes, registry) = TestThemes::load();
    let router = admin_appearance_routes(
        Arc::new(registry),
        Arc::new(StoreService::new(pool.clone())),
        pool.clone(),
        LoaderContext {
            product_service: Arc::new(stheno_product::ProductService::new(pool.clone())),
            pricing_service: Arc::new(stheno_pricing::PricingService::new(pool.clone())),
            inventory_service: Arc::new(stheno_inventory::InventoryService::new(pool.clone())),
            region_service: Arc::new(stheno_region::RegionService::new(pool.clone())),
        },
    )
    .merge(stheno_api_admin::admin_user_routes(users.clone()))
    .layer(Extension(Arc::new(
        TierConfig::from_toml(include_str!("../../../../config/tiers.toml"))
            .unwrap()
            .resolve(Tier::Free, &Default::default())
            .unwrap(),
    )))
    .layer(Extension(users))
    .layer(Extension(JwtClaims {
        sub: "appearance-fixture".to_owned(),
        actor_id: Some(user.id.to_string()),
        actor_type: Some("user".to_owned()),
        token_version: 1,
        exp: 0,
        iat: 0,
        jti: "appearance-fixture".to_owned(),
    }));
    (db, pool, router, themes)
}

async fn request(app: &Router, method: &str, path: &str, input: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from(input.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let body = to_bytes(body, 1024 * 1024).await.unwrap();
    (parts.status, serde_json::from_slice(&body).unwrap())
}

async fn assert_validation(path: &str, input: Value) {
    let (db, pool, app, _themes) = app("admin").await;
    let (status, body) = request(
        &app,
        "PUT",
        "/admin/appearance",
        json!({
            "theme_id": "fixture", "values": input
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["type"], "invalid_data");
    assert_eq!(body["errors"][0]["path"], path);
    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 0);
    drop(app);
    drop(pool);
    db.drop().await;
}

#[tokio::test]
async fn put_rejects_bad_colour_with_path() {
    assert_validation("canvas", json!({"canvas":"chartreuse"})).await;
}
#[tokio::test]
async fn put_rejects_out_of_range() {
    assert_validation("radius", json!({"radius":17})).await;
}
#[tokio::test]
async fn put_rejects_unknown_option() {
    assert_validation("style", json!({"style":"round"})).await;
}
#[tokio::test]
async fn put_rejects_javascript_url() {
    assert_validation("link", json!({"link":"javascript:alert(1)"})).await;
}
#[tokio::test]
async fn put_rejects_oversized_text() {
    assert_validation("caption", json!({"caption":"Too long"})).await;
}

#[tokio::test]
async fn put_persists_and_enqueues_one_purge() {
    let (db, pool, app, _themes) = app("owner").await;
    let (status, themes) = request(&app, "GET", "/admin/themes", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(themes["themes"][0]["schema"]["id"], "fixture");
    let (status, initial) = request(&app, "GET", "/admin/appearance", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert!(initial["theme_id"].is_null());
    let first = json!({"theme_id":"fixture","values":{"canvas":"#ABCDEF"}});
    let (status, document) = request(&app, "PUT", "/admin/appearance", first.clone()).await;
    assert_eq!(status, StatusCode::OK, "{document}");
    assert_eq!(document, first);
    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 1);
    let claim = theme_purge::claim(&pool).await.unwrap().unwrap();
    assert_eq!(claim.tenant_id, TestDb::TEST_TENANT);

    let second = json!({"theme_id":"fixture","values":{"radius":6}});
    let (status, document) = request(&app, "PUT", "/admin/appearance", second.clone()).await;
    assert_eq!(status, StatusCode::OK, "{document}");
    assert_eq!(
        request(&app, "GET", "/admin/appearance", Value::Null)
            .await
            .1,
        second
    );

    claim.complete(&pool).await.unwrap();
    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 1);
    assert!(theme_purge::claim(&pool).await.unwrap().is_none());
    tenant::with_tenant_conn(&pool, |conn| {
        Box::pin(async {
            use stheno_db::diesel_async::RunQueryDsl;
            stheno_db::diesel::sql_query(
                "UPDATE store.theme_purge SET lease_until = now() - interval '1 second'",
            )
            .execute(conn)
            .await
            .map_err(|error| stheno_db::Error::Database(error.to_string()))?;
            Ok(())
        })
    })
    .await
    .unwrap();
    let next = theme_purge::claim(&pool).await.unwrap().unwrap();
    assert!(next.after_hostname.is_none());
    next.advance(&pool, "next.example.test".to_owned())
        .await
        .unwrap();
    let remaining = theme_purge::claim(&pool).await.unwrap().unwrap();
    assert_eq!(
        remaining.after_hostname.as_deref(),
        Some("next.example.test")
    );
    remaining
        .retry(&pool, "provider temporarily unavailable".to_owned())
        .await
        .unwrap();
    assert!(theme_purge::claim(&pool).await.unwrap().is_none());
    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 1);
    db.execute("UPDATE store.theme_purge SET available_at = now() - interval '1 second'")
        .await;
    theme_purge::claim(&pool)
        .await
        .unwrap()
        .unwrap()
        .complete(&pool)
        .await
        .unwrap();
    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 0);
    drop(app);
    drop(pool);
    db.drop().await;
}

#[tokio::test]
async fn staff_without_branding_permission_gets_403() {
    let (db, pool, app, _themes) = app("member").await;
    let (status, body) = request(
        &app,
        "PUT",
        "/admin/appearance",
        json!({
            "theme_id":"fixture","values":{}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _) = request(
        &app,
        "POST",
        "/admin/invites",
        json!({"email":"test-invite@example.test", "role":"admin"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let actor = request(&app, "GET", "/admin/users/me", Value::Null).await.1;
    let id = actor["user"]["id"].as_str().unwrap();
    let (status, _) = request(
        &app,
        "POST",
        &format!("/admin/users/{id}"),
        json!({"role":"manager"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 0);
    drop(app);
    drop(pool);
    db.drop().await;
}

#[tokio::test]
async fn enqueue_failure_rolls_back_the_appearance_save() {
    let (db, pool, app, _themes) = app("admin").await;
    db.execute("ALTER TABLE store.theme_purge ADD CONSTRAINT fixture_force_enqueue_failure CHECK (false) NOT VALID")
        .await;
    let (status, body) = request(
        &app,
        "PUT",
        "/admin/appearance",
        json!({
            "theme_id":"fixture","values":{"radius":8}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(request(&app, "GET", "/admin/appearance", Value::Null)
        .await
        .1["theme_id"]
        .is_null());
    assert_eq!(
        db.count("SELECT count(*) FROM store.theme_setting").await,
        0
    );
    drop(app);
    drop(pool);
    db.drop().await;
}

#[tokio::test]
async fn preview_renders_unsaved_values_without_enqueuing_a_purge() {
    let (db, pool, app, _themes) = app("admin").await;
    let (status, body) = request(
        &app,
        "POST",
        "/admin/appearance/preview",
        json!({
            "theme_id":"fixture","values":{"canvas":"#123ABC","caption":"Draft"}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let html = body["html"].as_str().unwrap();
    assert!(html.contains("data:text&#x2f;css"));
    assert!(html.contains("--theme-canvas:#123ABC;"));
    assert!(html.contains("Draft"));
    assert!(html.contains("form-action 'none'"));
    assert_eq!(
        db.count("SELECT count(*) FROM store.theme_setting").await,
        0
    );
    assert_eq!(db.count("SELECT count(*) FROM store.theme_purge").await, 0);
    drop(app);
    drop(pool);
    db.drop().await;
}

#[tokio::test]
async fn a_deactivated_actor_cannot_manage_appearance_or_bootstrap() {
    let (db, pool, app, _themes) = app("owner").await;
    let (status, user) = request(&app, "GET", "/admin/users/me", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{user}");
    let actor_id = user["user"]["id"].as_str().unwrap();
    UserService::new(pool.clone())
        .delete_user(actor_id)
        .await
        .unwrap();
    assert_eq!(
        request(&app, "GET", "/admin/users/me", Value::Null).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            "PUT",
            "/admin/appearance",
            json!({"theme_id":"fixture","values":{}}),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        db.count("SELECT count(*) FROM store.theme_setting").await,
        0
    );
    drop(app);
    drop(pool);
    db.drop().await;
}
