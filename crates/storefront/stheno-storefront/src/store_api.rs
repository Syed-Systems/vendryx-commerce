//! In-process Store API client for server-rendered storefront handlers.

use axum::{
    body::{to_bytes, Body},
    http::{
        header::{AUTHORIZATION, CONTENT_TYPE},
        HeaderMap, HeaderValue, Method, Request, StatusCode,
    },
    Router,
};
use serde_json::Value;
use std::sync::Arc;
use stheno_api_core::Entitlements;
use stheno_types::Error;
use tower::ServiceExt;

/// Upper bound on an internal Store API response payload read into memory.
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

/// Calls the engine's Store API router in process without a network hop.
#[derive(Debug, Clone)]
pub struct StoreApi {
    router: Router,
}

/// Decoded status and body returned by an in-process Store API call.
#[derive(Debug, Clone)]
pub struct StoreApiResponse {
    pub status: StatusCode,
    pub body: Value,
}

impl StoreApi {
    /// Wraps the composed Store API router for in-process dispatch.
    pub fn new(router: Router) -> Self {
        Self { router }
    }

    /// Dispatches a Store API request in process.
    ///
    /// `token` is the shopper JWT from the cookie (T4.3), sent as `Authorization: Bearer`.
    pub async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        token: Option<&str>,
    ) -> Result<StoreApiResponse, Error> {
        let request = build_request(method, path, body, token, None)?;
        self.call_request(request).await
    }

    /// Dispatches a Store API request in process with extra request headers (such as `Host`).
    pub async fn call_with_headers(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        token: Option<&str>,
        headers: &HeaderMap,
    ) -> Result<StoreApiResponse, Error> {
        let request = build_request(method, path, body, token, Some(headers))?;
        self.call_request(request).await
    }

    /// Dispatches a Store API request in process with resolved tenant entitlements attached.
    pub async fn call_with_entitlements(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        token: Option<&str>,
        entitlements: &Arc<Entitlements>,
    ) -> Result<StoreApiResponse, Error> {
        let mut request = build_request(method, path, body, token, None)?;
        request.extensions_mut().insert(Arc::clone(entitlements));
        self.call_request(request).await
    }

    /// Dispatches a pre-built request against the Store API router and decodes the response body.
    pub async fn call_request(&self, request: Request<Body>) -> Result<StoreApiResponse, Error> {
        let response = match self.router.clone().oneshot(request).await {
            Ok(response) => response,
            Err(infallible) => match infallible {},
        };
        let status = response.status();
        let bytes = to_bytes(response.into_body(), MAX_RESPONSE_BYTES)
            .await
            .map_err(|err| Error::Internal(Box::new(err)))?;
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            match serde_json::from_slice(&bytes) {
                Ok(value) => value,
                Err(_) => Value::String(String::from_utf8_lossy(&bytes).into_owned()),
            }
        };

        Ok(StoreApiResponse { status, body })
    }
}

fn build_request(
    method: Method,
    path: &str,
    body: Option<Value>,
    token: Option<&str>,
    extra_headers: Option<&HeaderMap>,
) -> Result<Request<Body>, Error> {
    let has_body = body.is_some();
    let payload = match body {
        Some(value) => {
            let bytes = serde_json::to_vec(&value).map_err(|err| Error::Internal(Box::new(err)))?;
            Body::from(bytes)
        }
        None => Body::empty(),
    };

    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .body(payload)
        .map_err(|err| Error::Invalid {
            code: "invalid_store_api_request",
            message: err.to_string(),
            field: None,
        })?;

    if let Some(extra) = extra_headers {
        for (name, value) in extra.iter() {
            request.headers_mut().append(name.clone(), value.clone());
        }
    }

    if has_body {
        request
            .headers_mut()
            .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    }

    if let Some(tok) = token {
        let auth_value =
            HeaderValue::from_str(&format!("Bearer {tok}")).map_err(|err| Error::Invalid {
                code: "invalid_token",
                message: err.to_string(),
                field: Some("authorization".to_owned()),
            })?;
        request.headers_mut().insert(AUTHORIZATION, auth_value);
    }

    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        extract::Json,
        http::{header::HOST, HeaderMap, StatusCode},
        response::IntoResponse,
        routing::{get, post},
    };
    use serde_json::json;

    async fn echo_json(headers: HeaderMap, Json(body): Json<Value>) -> impl IntoResponse {
        let content_type = headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        (
            StatusCode::CREATED,
            Json(json!({
                "content_type": content_type,
                "received": body,
            })),
        )
    }

    async fn protected_me(headers: HeaderMap) -> impl IntoResponse {
        match headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
        {
            Some("Bearer valid-jwt") => (StatusCode::OK, Json(json!({ "id": "cust_1" }))),
            _ => (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "message": "Unauthorized" })),
            ),
        }
    }

    async fn forward_headers(headers: HeaderMap) -> impl IntoResponse {
        let host = headers
            .get(HOST)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let auth = headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        Json(json!({ "host": host, "authorization": auth }))
    }

    fn test_router() -> Router {
        Router::new()
            .route(
                "/store/regions",
                get(|| async { Json(json!({ "regions": [{ "id": "reg_1" }] })) }),
            )
            .route("/store/carts", post(echo_json))
            .route("/store/customers/me", get(protected_me))
            .route("/store/empty", get(|| async { StatusCode::NO_CONTENT }))
            .route(
                "/store/plain-error",
                get(|| async { (StatusCode::BAD_GATEWAY, "upstream plain text") }),
            )
            .route("/store/headers", get(forward_headers))
    }

    #[tokio::test]
    async fn json_get_returns_status_and_parsed_body() {
        let api = StoreApi::new(test_router());
        let response = api
            .call(Method::GET, "/store/regions", None, None)
            .await
            .unwrap();

        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.body, json!({ "regions": [{ "id": "reg_1" }] }));
    }

    #[tokio::test]
    async fn json_post_sets_content_type_and_forwards_body() {
        let api = StoreApi::new(test_router());
        let response = api
            .call(
                Method::POST,
                "/store/carts",
                Some(json!({ "region_id": "reg_1" })),
                None,
            )
            .await
            .unwrap();

        assert_eq!(response.status, StatusCode::CREATED);
        assert_eq!(
            response.body,
            json!({
                "content_type": "application/json",
                "received": { "region_id": "reg_1" },
            })
        );
    }

    #[tokio::test]
    async fn bearer_token_is_forwarded_as_authorization_header() {
        let api = StoreApi::new(test_router());

        let unauthenticated = api
            .call(Method::GET, "/store/customers/me", None, None)
            .await
            .unwrap();
        assert_eq!(unauthenticated.status, StatusCode::UNAUTHORIZED);

        let authenticated = api
            .call(Method::GET, "/store/customers/me", None, Some("valid-jwt"))
            .await
            .unwrap();
        assert_eq!(authenticated.status, StatusCode::OK);
        assert_eq!(authenticated.body, json!({ "id": "cust_1" }));
    }

    #[tokio::test]
    async fn empty_and_non_json_bodies_are_handled() {
        let api = StoreApi::new(test_router());

        let empty = api
            .call(Method::GET, "/store/empty", None, None)
            .await
            .unwrap();
        assert_eq!(empty.status, StatusCode::NO_CONTENT);
        assert_eq!(empty.body, Value::Null);

        let plain = api
            .call(Method::GET, "/store/plain-error", None, None)
            .await
            .unwrap();
        assert_eq!(plain.status, StatusCode::BAD_GATEWAY);
        assert_eq!(plain.body, Value::String("upstream plain text".to_owned()));
    }

    #[tokio::test]
    async fn call_with_headers_forwards_extra_headers_and_overrides_token() {
        let api = StoreApi::new(test_router());
        let mut headers = HeaderMap::new();
        headers.insert(HOST, HeaderValue::from_static("shop.example.test"));
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer stale"));

        let response = api
            .call_with_headers(
                Method::GET,
                "/store/headers",
                None,
                Some("fresh-jwt"),
                &headers,
            )
            .await
            .unwrap();

        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(
            response.body,
            json!({
                "host": "shop.example.test",
                "authorization": "Bearer fresh-jwt",
            })
        );
    }

    #[tokio::test]
    async fn invalid_token_returns_error_without_panicking() {
        let api = StoreApi::new(test_router());
        let err = api
            .call(Method::GET, "/store/regions", None, Some("bad\r\ntoken"))
            .await
            .unwrap_err();

        assert!(matches!(
            err,
            Error::Invalid {
                code: "invalid_token",
                ..
            }
        ));
    }
}
