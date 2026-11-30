//! Admin API for merchant-managed store pages (about and policies).

use std::sync::Arc;

use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use stheno_auth::JwtClaims;
use stheno_db::{tenant, DbPool};
use stheno_http::HttpError;
use stheno_store::{theme_purge, CreateStorePageInput, StoreService, UpdateStorePageInput};
use stheno_user::UserService;

use crate::appearance::require_branding_permission;

#[derive(Clone)]
struct StorePagesContext {
    store: Arc<StoreService>,
    pool: DbPool,
}

#[derive(Debug, Deserialize, Default)]
pub struct ListStorePagesQuery {
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

/// Explicit Admin create request DTO (AGENTS.md §2.9).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateStorePageRequest {
    pub handle: String,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub published: bool,
}

/// Explicit Admin update request DTO (AGENTS.md §2.9).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateStorePageRequest {
    pub handle: Option<String>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub published: Option<bool>,
}

/// Formats the tenant-scoped cache tag for a store page.
pub fn page_cache_tag(tenant_id: &str, handle: &str) -> String {
    format!("tenant:{tenant_id}:page:{handle}")
}

/// Mounts admin CRUD routes for store pages (`GET`/`POST /admin/store-pages`,
/// `GET`/`POST`/`DELETE /admin/store-pages/{id}`).
pub fn admin_store_page_routes(store: Arc<StoreService>, pool: DbPool) -> Router {
    Router::new()
        .route(
            "/admin/store-pages",
            get(list_store_pages).post(create_store_page),
        )
        .route(
            "/admin/store-pages/{id}",
            get(get_store_page)
                .post(update_store_page)
                .delete(delete_store_page),
        )
        .with_state(StorePagesContext { store, pool })
}

async fn list_store_pages(
    State(ctx): State<StorePagesContext>,
    Query(query): Query<ListStorePagesQuery>,
) -> Result<impl IntoResponse, Response> {
    let all = ctx
        .store
        .list_store_pages()
        .await
        .map_err(|err| HttpError(err).into_response())?;

    let count = all.len();
    let offset = query.offset.unwrap_or(0);
    let limit = query.limit.unwrap_or(50);
    let pages: Vec<_> = all.into_iter().skip(offset).take(limit).collect();

    Ok((
        StatusCode::OK,
        Json(json!({
            "store_pages": pages,
            "count": count,
            "offset": offset,
            "limit": limit,
        })),
    ))
}

async fn get_store_page(
    State(ctx): State<StorePagesContext>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, Response> {
    let page = ctx
        .store
        .get_store_page(&id)
        .await
        .map_err(|err| HttpError(err).into_response())?;

    Ok((StatusCode::OK, Json(json!({ "store_page": page }))))
}

async fn create_store_page(
    State(ctx): State<StorePagesContext>,
    Extension(claims): Extension<JwtClaims>,
    Extension(users): Extension<Arc<UserService>>,
    Json(input): Json<CreateStorePageRequest>,
) -> Result<impl IntoResponse, Response> {
    require_branding_permission(&users, &claims).await?;

    let store = ctx.store;
    let service_input = CreateStorePageInput {
        handle: input.handle,
        title: input.title,
        body: input.body,
        published: Some(input.published),
    };

    let page = tenant::with_tenant_conn(&ctx.pool, move |conn| {
        Box::pin(async move {
            let page = store.create_store_page_on(conn, service_input).await?;
            theme_purge::enqueue(conn).await?;
            Ok(page)
        })
    })
    .await
    .map_err(|err| HttpError(err).into_response())?;

    Ok((StatusCode::CREATED, Json(json!({ "store_page": page }))))
}

async fn update_store_page(
    State(ctx): State<StorePagesContext>,
    Extension(claims): Extension<JwtClaims>,
    Extension(users): Extension<Arc<UserService>>,
    Path(id): Path<String>,
    Json(input): Json<UpdateStorePageRequest>,
) -> Result<impl IntoResponse, Response> {
    require_branding_permission(&users, &claims).await?;

    let store = ctx.store;
    let service_input = UpdateStorePageInput {
        handle: input.handle,
        title: input.title,
        body: input.body,
        published: input.published,
    };

    let page = tenant::with_tenant_conn(&ctx.pool, move |conn| {
        Box::pin(async move {
            let page = store.update_store_page_on(conn, &id, service_input).await?;
            theme_purge::enqueue(conn).await?;
            Ok(page)
        })
    })
    .await
    .map_err(|err| HttpError(err).into_response())?;

    Ok((StatusCode::OK, Json(json!({ "store_page": page }))))
}

async fn delete_store_page(
    State(ctx): State<StorePagesContext>,
    Extension(claims): Extension<JwtClaims>,
    Extension(users): Extension<Arc<UserService>>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, Response> {
    require_branding_permission(&users, &claims).await?;

    let store = ctx.store;
    let page_id = id.clone();

    tenant::with_tenant_conn(&ctx.pool, move |conn| {
        Box::pin(async move {
            store.delete_store_page_on(conn, &page_id).await?;
            theme_purge::enqueue(conn).await?;
            Ok(())
        })
    })
    .await
    .map_err(|err| HttpError(err).into_response())?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "id": id,
            "object": "store_page",
            "deleted": true,
        })),
    ))
}
