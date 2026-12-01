//! Admin API for the theme registry and tenant-owned theme settings.

use std::sync::Arc;

use axum::{
    extract::{Extension, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use stheno_api_core::entitlements::Entitlements;
use stheno_auth::JwtClaims;
use stheno_db::{tenant, DbPool, Error};
use stheno_store::{theme_purge, StoreService};
use stheno_storefront::{
    loaders::LoaderContext,
    preview_theme,
    schema::{validate_values, ValidationError},
    themes::ThemeRegistry,
    StorefrontContext,
};
use stheno_user::UserService;

#[derive(Clone)]
struct AppearanceContext {
    registry: Arc<ThemeRegistry>,
    store: Arc<StoreService>,
    pool: DbPool,
    loaders: LoaderContext,
}

/// Mounts the storefront theme catalog and the appearance document.
pub fn admin_appearance_routes(
    registry: Arc<ThemeRegistry>,
    store: Arc<StoreService>,
    pool: DbPool,
    loaders: LoaderContext,
) -> Router {
    Router::new()
        .route("/admin/themes", get(list_themes))
        .route("/admin/appearance", get(get_appearance).put(put_appearance))
        .route("/admin/appearance/preview", post(preview_appearance))
        .with_state(AppearanceContext {
            registry,
            store,
            pool,
            loaders,
        })
}

async fn list_themes(State(ctx): State<AppearanceContext>) -> Json<Value> {
    let themes: Vec<Value> = ctx.registry.ids().iter().filter_map(|id| {
        let theme = ctx.registry.get(id)?;
        Some(json!({"id": theme.id(), "name": theme.manifest().name, "schema": theme.manifest()}))
    }).collect();
    Json(json!({"themes": themes}))
}

async fn get_appearance(State(ctx): State<AppearanceContext>) -> Result<Json<Value>, Response> {
    let active = ctx
        .store
        .read_active_theme_setting()
        .await
        .map_err(appearance_error)?;
    Ok(Json(match active {
        Some(setting) => json!({"theme_id": setting.theme_id, "values": setting.values}),
        None => json!({"theme_id": null, "values": {}}),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppearanceInput {
    theme_id: String,
    values: Value,
}

fn invalid_values(errors: Vec<ValidationError>) -> Response {
    let errors: Vec<Value> = errors
        .into_iter()
        .map(|err| json!({"path": err.path, "message": err.message}))
        .collect();
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"type": "invalid_data", "errors": errors})),
    )
        .into_response()
}

async fn put_appearance(
    State(ctx): State<AppearanceContext>,
    Extension(claims): Extension<JwtClaims>,
    Extension(users): Extension<Arc<UserService>>,
    Json(input): Json<AppearanceInput>,
) -> Result<Json<Value>, Response> {
    let actor = require_branding_permission(&users, &claims).await?;
    let theme_id = validate_appearance(&ctx.registry, &input)?.to_owned();
    let values = input.values;
    let store = ctx.store;
    let setting = tenant::with_tenant_conn(&ctx.pool, move |conn| {
        Box::pin(async move {
            let setting = store
                .save_active_theme_setting_on(conn, &theme_id, &values, &actor)
                .await?;
            theme_purge::enqueue(conn).await?;
            Ok(setting)
        })
    })
    .await
    .map_err(appearance_error)?;
    Ok(Json(
        json!({"theme_id": setting.theme_id, "values": setting.values}),
    ))
}

fn validate_appearance<'a>(
    registry: &'a ThemeRegistry,
    input: &AppearanceInput,
) -> Result<&'a str, Response> {
    let Some(theme) = registry.get(&input.theme_id) else {
        return Err(invalid_values(vec![ValidationError {
            path: "theme_id".to_owned(),
            message: "Unknown storefront theme".to_owned(),
        }]));
    };
    validate_values(theme.manifest(), &input.values).map_err(invalid_values)?;
    Ok(theme.id())
}

async fn preview_appearance(
    State(ctx): State<AppearanceContext>,
    Extension(claims): Extension<JwtClaims>,
    Extension(users): Extension<Arc<UserService>>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    Json(input): Json<AppearanceInput>,
) -> Result<impl IntoResponse, Response> {
    require_branding_permission(&users, &claims).await?;
    let theme_id = validate_appearance(&ctx.registry, &input)?.to_owned();
    let html = preview_theme(
        &StorefrontContext {
            store_service: ctx.store,
            loaders: ctx.loaders,
            store_api: None,
        },
        ctx.registry,
        &theme_id,
        &input.values,
        &entitlements,
    )
    .await
    .map_err(appearance_error)?;
    Ok((
        [(axum::http::header::CACHE_CONTROL, "private, no-store")],
        Json(json!({"html": html})),
    ))
}

pub(crate) async fn require_branding_permission(
    users: &UserService,
    claims: &JwtClaims,
) -> Result<String, Response> {
    if let Some(id) = claims.actor_id.as_deref() {
        match users.get_active_user(id).await {
            Ok(user) if matches!(user.role.as_str(), "owner" | "admin") => return Ok(id.to_owned()),
            Ok(_) | Err(Error::NotFound { .. }) => {}
            Err(err) => return Err(appearance_error(err)),
        }
    }
    Err(management_forbidden())
}

pub(crate) fn management_forbidden() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "type": "not_allowed",
            "message": "Only a store owner or admin can make this change."
        })),
    )
        .into_response()
}

fn appearance_error(error: Error) -> Response {
    tracing::error!(%error, "storefront appearance operation failed");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({
            "type": "internal_error",
            "message": "The storefront appearance operation failed."
        })),
    )
        .into_response()
}
