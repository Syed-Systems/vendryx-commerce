//! Store page endpoint — `GET /store/pages/{handle}` (T4.10).
//!
//! Serves published merchant content pages (about, policies) with public edge
//! cache headers (`Cache-Tag: tenant:<id>:page:<handle>`). Missing or
//! unpublished pages return 404.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use stheno_store::{StorePageDTO, StoreService};
use stheno_types::Error;

use crate::products::ErrorResponse;

#[derive(Clone)]
pub struct StorePageContext {
    pub store_service: Arc<StoreService>,
}

#[derive(Debug, Serialize)]
pub struct GetStorePageResponse {
    pub page: StorePageDTO,
}

/// Mounts the public Store API route `GET /store/pages/{handle}`.
pub fn store_page_routes(store_service: Arc<StoreService>) -> Router {
    Router::new()
        .route("/store/pages/{handle}", get(get_store_page))
        .with_state(StorePageContext { store_service })
}

/// `GET /store/pages/{handle}` — returns a published store page with public cache headers.
pub async fn get_store_page(
    State(ctx): State<StorePageContext>,
    Path(handle): Path<String>,
) -> Result<(HeaderMap, Json<GetStorePageResponse>), Response> {
    match ctx
        .store_service
        .get_published_store_page_by_handle(&handle)
        .await
    {
        Ok(page) => {
            let tenant_id = stheno_db::tenant::current().unwrap_or_default();
            let headers = crate::cache::public_cache_headers(
                &tenant_id,
                &[("page", page.handle.as_str())],
                false,
            );
            Ok((headers, Json(GetStorePageResponse { page })))
        }
        Err(Error::NotFound { .. }) => Err((
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                r#type: "not_found".to_string(),
                message: format!("Page with handle {handle} was not found"),
            }),
        )
            .into_response()),
        Err(err) => {
            tracing::error!(error = %err, handle = %handle, "failed to load store page");
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    r#type: "unexpected_state".to_string(),
                    message: "Failed to load store page".to_string(),
                }),
            )
                .into_response())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::store_page_routes;
    use axum::body::{to_bytes, Body};
    use axum::http::{header, Request, StatusCode};
    use serde_json::Value;
    use std::sync::Arc;
    use stheno_db::testing::TestDb;
    use stheno_db::{create_pool, tenant};
    use stheno_store::{CreateStorePageInput, StoreService};
    use tower::ServiceExt;

    #[tokio::test]
    async fn unpublished_page_is_404_and_published_carries_page_tag() {
        let db = TestDb::migrated().await;
        let pool = create_pool(&db.url, 5).expect("pool");
        let store = Arc::new(StoreService::new(pool));
        let app = store_page_routes(store.clone());

        tenant::scope("ten_store_pages_api", async {
            store
                .create_store_page(CreateStorePageInput {
                    handle: "draft-about".to_string(),
                    title: "Draft".to_string(),
                    body: "<p>Draft</p>".to_string(),
                    published: Some(false),
                })
                .await
                .expect("create draft");

            store
                .create_store_page(CreateStorePageInput {
                    handle: "about".to_string(),
                    title: "About".to_string(),
                    body: "<p>Published</p>".to_string(),
                    published: Some(true),
                })
                .await
                .expect("create published");

            let draft_resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/store/pages/draft-about")
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(draft_resp.status(), StatusCode::NOT_FOUND);

            let live_resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/store/pages/about")
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(live_resp.status(), StatusCode::OK);
            assert_eq!(
                live_resp
                    .headers()
                    .get("cache-tag")
                    .and_then(|v| v.to_str().ok()),
                Some("tenant:ten_store_pages_api:page:about")
            );
            assert!(live_resp.headers().get(header::SET_COOKIE).is_none());

            let body = to_bytes(live_resp.into_body(), 1024 * 1024)
                .await
                .expect("body");
            let json: Value = serde_json::from_slice(&body).expect("json");
            assert_eq!(json["page"]["handle"], "about");
            assert_eq!(json["page"]["title"], "About");
            assert_eq!(json["page"]["body"], "<p>Published</p>");
        })
        .await;

        db.drop().await;
    }
}
