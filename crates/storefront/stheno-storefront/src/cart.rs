//! Server-rendered cart actions, page loader, and count endpoint.

use crate::cache::private_headers;
use crate::region::{is_file_like_segment, resolve_region};
use crate::session::{
    build_host_cookie, clear_host_cookie, cookie_value, verify_same_origin_post, CART_COOKIE,
    SHOPPER_COOKIE,
};
use crate::store_api::{StoreApi, StoreApiResponse};
use axum::{
    extract::{Extension, Form, Path, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use stheno_api_core::Entitlements;
use stheno_region::RegionService;

/// Lifetime of the `__Host-stheno-cart` cookie (30 days).
pub const CART_COOKIE_MAX_AGE_SECS: i64 = 30 * 24 * 60 * 60;

/// Dependencies required by storefront cart mutation and count handlers.
#[derive(Clone)]
pub struct CartState {
    pub store_api: StoreApi,
    pub region_service: Arc<RegionService>,
}

/// Mounts the engine's storefront cart mutation routes and count island endpoint.
pub fn cart_action_routes(state: CartState) -> Router {
    Router::new()
        .route("/{country}/cart/add", post(add_to_cart))
        .route("/{country}/cart/update", post(update_cart_line))
        .route("/{country}/cart/remove", post(remove_cart_line))
        .route("/_sf/cart-count", get(cart_count))
        .with_state(state)
}

/// Loads the shopper's cart for `GET /{country}/cart`, returning `Null` when absent or 404.
pub async fn load_cart_for_page(
    store_api: &StoreApi,
    headers: &HeaderMap,
    entitlements: &Arc<Entitlements>,
) -> Result<Value, stheno_types::Error> {
    let Some(cart_id) = valid_cookie_id(headers, CART_COOKIE) else {
        return Ok(Value::Null);
    };
    let shopper_token = cookie_value(headers, SHOPPER_COOKIE);
    let response = store_api
        .call_with_entitlements(
            Method::GET,
            &format!("/store/carts/{cart_id}"),
            None,
            shopper_token.as_deref(),
            entitlements,
        )
        .await?;
    if response.status == StatusCode::OK {
        Ok(response.body.get("cart").cloned().unwrap_or(Value::Null))
    } else {
        Ok(Value::Null)
    }
}

#[derive(Deserialize)]
struct AddToCartForm {
    variant_id: String,
    #[serde(default = "default_quantity")]
    quantity: i32,
}

#[derive(Deserialize)]
struct UpdateCartLineForm {
    line_id: String,
    quantity: i32,
}

#[derive(Deserialize)]
struct RemoveCartLineForm {
    line_id: String,
}

fn default_quantity() -> i32 {
    1
}

async fn add_to_cart(
    State(state): State<CartState>,
    Path(country): Path<String>,
    headers: HeaderMap,
    entitlements: Option<Extension<Arc<Entitlements>>>,
    Form(form): Form<AddToCartForm>,
) -> Response {
    if let Err(status) = verify_same_origin_post(&headers) {
        return (status, private_headers()).into_response();
    }
    if is_file_like_segment(&country) {
        return (StatusCode::NOT_FOUND, private_headers()).into_response();
    }
    let region = match resolve_region(&state.region_service, &country).await {
        Ok(Some(region)) => region,
        Ok(None) => return (StatusCode::NOT_FOUND, private_headers()).into_response(),
        Err(error) => return internal_error(error),
    };

    let json_requested = wants_json(&headers);
    let variant_id = form.variant_id.trim();
    if variant_id.is_empty() || form.quantity <= 0 {
        return bad_request(
            json_requested,
            "A valid variant_id and positive quantity are required",
        );
    }

    let shopper_token = cookie_value(&headers, SHOPPER_COOKIE);
    let ent = entitlements.as_ref().map(|Extension(e)| e);
    let line_payload = json!({
        "variant_id": variant_id,
        "quantity": form.quantity,
    });

    if let Some(cart_id) = valid_cookie_id(&headers, CART_COOKIE) {
        let add_res = match call_store_api(
            &state.store_api,
            Method::POST,
            &format!("/store/carts/{cart_id}/line-items"),
            Some(line_payload.clone()),
            shopper_token.as_deref(),
            ent,
        )
        .await
        {
            Ok(res) => res,
            Err(error) => return internal_error(error),
        };
        if add_res.status != StatusCode::NOT_FOUND {
            return cart_mutation_response(json_requested, &country, private_headers(), add_res);
        }
    }

    let create_res = match call_store_api(
        &state.store_api,
        Method::POST,
        "/store/carts",
        Some(json!({
            "region_id": region.id.to_string(),
            "currency_code": region.currency_code.to_ascii_lowercase(),
        })),
        shopper_token.as_deref(),
        ent,
    )
    .await
    {
        Ok(res) => res,
        Err(error) => return internal_error(error),
    };

    if !create_res.status.is_success() {
        return cart_mutation_response(json_requested, &country, private_headers(), create_res);
    }

    let Some(new_cart_id) = create_res
        .body
        .get("cart")
        .and_then(|cart| cart.get("id"))
        .and_then(Value::as_str)
        .filter(|id| is_safe_path_segment(id))
    else {
        return internal_error("Store API did not return a valid cart id");
    };

    let mut response_headers = private_headers();
    match build_host_cookie(CART_COOKIE, new_cart_id, CART_COOKIE_MAX_AGE_SECS) {
        Ok(cookie) => {
            response_headers.insert(header::SET_COOKIE, cookie);
        }
        Err(error) => return internal_error(error),
    }

    let add_res = match call_store_api(
        &state.store_api,
        Method::POST,
        &format!("/store/carts/{new_cart_id}/line-items"),
        Some(line_payload),
        shopper_token.as_deref(),
        ent,
    )
    .await
    {
        Ok(res) => res,
        Err(error) => return internal_error(error),
    };

    cart_mutation_response(json_requested, &country, response_headers, add_res)
}

async fn update_cart_line(
    State(state): State<CartState>,
    Path(country): Path<String>,
    headers: HeaderMap,
    entitlements: Option<Extension<Arc<Entitlements>>>,
    Form(form): Form<UpdateCartLineForm>,
) -> Response {
    if let Err(status) = verify_same_origin_post(&headers) {
        return (status, private_headers()).into_response();
    }
    if is_file_like_segment(&country) {
        return (StatusCode::NOT_FOUND, private_headers()).into_response();
    }
    match resolve_region(&state.region_service, &country).await {
        Ok(Some(_)) => {}
        Ok(None) => return (StatusCode::NOT_FOUND, private_headers()).into_response(),
        Err(error) => return internal_error(error),
    }

    let json_requested = wants_json(&headers);
    let line_id = form.line_id.trim();
    if !is_safe_path_segment(line_id) || form.quantity < 0 {
        return bad_request(
            json_requested,
            "A valid line_id and non-negative quantity are required",
        );
    }

    let Some(cart_id) = valid_cookie_id(&headers, CART_COOKIE) else {
        return missing_cart_response(json_requested, &country, false);
    };

    let shopper_token = cookie_value(&headers, SHOPPER_COOKIE);
    let ent = entitlements.as_ref().map(|Extension(e)| e);

    match verify_line_in_cart(
        &state.store_api,
        &cart_id,
        line_id,
        shopper_token.as_deref(),
        ent,
    )
    .await
    {
        Ok(LineLookup::Found) => {}
        Ok(LineLookup::CartNotFound) => {
            return missing_cart_response(json_requested, &country, true)
        }
        Ok(LineLookup::LineNotFound) => {
            return missing_line_response(json_requested, &country);
        }
        Err(error) => return internal_error(error),
    }

    let mut api_response = if form.quantity == 0 {
        match call_store_api(
            &state.store_api,
            Method::DELETE,
            &format!("/store/carts/{cart_id}/line-items/{line_id}"),
            None,
            shopper_token.as_deref(),
            ent,
        )
        .await
        {
            Ok(res) => res,
            Err(error) => return internal_error(error),
        }
    } else {
        match call_store_api(
            &state.store_api,
            Method::POST,
            &format!("/store/carts/{cart_id}/line-items/{line_id}"),
            Some(json!({ "quantity": form.quantity })),
            shopper_token.as_deref(),
            ent,
        )
        .await
        {
            Ok(res) => res,
            Err(error) => return internal_error(error),
        }
    };

    if form.quantity == 0 && api_response.status.is_success() {
        api_response.body = normalize_delete_cart_response(api_response.body);
    }

    cart_mutation_response(json_requested, &country, private_headers(), api_response)
}

async fn remove_cart_line(
    State(state): State<CartState>,
    Path(country): Path<String>,
    headers: HeaderMap,
    entitlements: Option<Extension<Arc<Entitlements>>>,
    Form(form): Form<RemoveCartLineForm>,
) -> Response {
    if let Err(status) = verify_same_origin_post(&headers) {
        return (status, private_headers()).into_response();
    }
    if is_file_like_segment(&country) {
        return (StatusCode::NOT_FOUND, private_headers()).into_response();
    }
    match resolve_region(&state.region_service, &country).await {
        Ok(Some(_)) => {}
        Ok(None) => return (StatusCode::NOT_FOUND, private_headers()).into_response(),
        Err(error) => return internal_error(error),
    }

    let json_requested = wants_json(&headers);
    let line_id = form.line_id.trim();
    if !is_safe_path_segment(line_id) {
        return bad_request(json_requested, "A valid line_id is required");
    }

    let Some(cart_id) = valid_cookie_id(&headers, CART_COOKIE) else {
        return missing_cart_response(json_requested, &country, false);
    };

    let shopper_token = cookie_value(&headers, SHOPPER_COOKIE);
    let ent = entitlements.as_ref().map(|Extension(e)| e);

    match verify_line_in_cart(
        &state.store_api,
        &cart_id,
        line_id,
        shopper_token.as_deref(),
        ent,
    )
    .await
    {
        Ok(LineLookup::Found) => {}
        Ok(LineLookup::CartNotFound) => {
            return missing_cart_response(json_requested, &country, true)
        }
        Ok(LineLookup::LineNotFound) => {
            return missing_line_response(json_requested, &country);
        }
        Err(error) => return internal_error(error),
    }

    let mut api_response = match call_store_api(
        &state.store_api,
        Method::DELETE,
        &format!("/store/carts/{cart_id}/line-items/{line_id}"),
        None,
        shopper_token.as_deref(),
        ent,
    )
    .await
    {
        Ok(res) => res,
        Err(error) => return internal_error(error),
    };

    if api_response.status.is_success() {
        api_response.body = normalize_delete_cart_response(api_response.body);
    }

    cart_mutation_response(json_requested, &country, private_headers(), api_response)
}

async fn cart_count(
    State(state): State<CartState>,
    headers: HeaderMap,
    entitlements: Option<Extension<Arc<Entitlements>>>,
) -> Response {
    let response_headers = private_headers();
    let Some(cart_id) = valid_cookie_id(&headers, CART_COOKIE) else {
        return (
            StatusCode::OK,
            response_headers,
            Json(json!({ "count": 0 })),
        )
            .into_response();
    };
    let shopper_token = cookie_value(&headers, SHOPPER_COOKIE);
    let ent = entitlements.as_ref().map(|Extension(e)| e);

    let res = match call_store_api(
        &state.store_api,
        Method::GET,
        &format!("/store/carts/{cart_id}"),
        None,
        shopper_token.as_deref(),
        ent,
    )
    .await
    {
        Ok(res) => res,
        Err(error) => return internal_error(error),
    };

    let count = if res.status == StatusCode::OK {
        res.body.get("cart").map(sum_cart_quantity).unwrap_or(0)
    } else if res.status == StatusCode::NOT_FOUND {
        0
    } else {
        return internal_error(format!("Store API returned {} for cart count", res.status));
    };

    (
        StatusCode::OK,
        response_headers,
        Json(json!({ "count": count })),
    )
        .into_response()
}

enum LineLookup {
    Found,
    CartNotFound,
    LineNotFound,
}

async fn verify_line_in_cart(
    store_api: &StoreApi,
    cart_id: &str,
    line_id: &str,
    shopper_token: Option<&str>,
    entitlements: Option<&Arc<Entitlements>>,
) -> Result<LineLookup, stheno_types::Error> {
    let res = call_store_api(
        store_api,
        Method::GET,
        &format!("/store/carts/{cart_id}"),
        None,
        shopper_token,
        entitlements,
    )
    .await?;

    if res.status == StatusCode::NOT_FOUND {
        return Ok(LineLookup::CartNotFound);
    }
    if !res.status.is_success() {
        return Err(stheno_types::Error::Invalid {
            code: "cart_lookup_failed",
            message: format!("Store API returned {} while reading cart", res.status),
            field: None,
        });
    }

    let found = res
        .body
        .get("cart")
        .and_then(|cart| cart.get("items"))
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items
                .iter()
                .any(|item| item.get("id").and_then(Value::as_str) == Some(line_id))
        });

    Ok(if found {
        LineLookup::Found
    } else {
        LineLookup::LineNotFound
    })
}

async fn call_store_api(
    store_api: &StoreApi,
    method: Method,
    path: &str,
    body: Option<Value>,
    token: Option<&str>,
    entitlements: Option<&Arc<Entitlements>>,
) -> Result<StoreApiResponse, stheno_types::Error> {
    match entitlements {
        Some(ent) => {
            store_api
                .call_with_entitlements(method, path, body, token, ent)
                .await
        }
        None => store_api.call(method, path, body, token).await,
    }
}

fn normalize_delete_cart_response(body: Value) -> Value {
    match body.get("parent").cloned() {
        Some(parent) => json!({ "cart": parent }),
        None => body,
    }
}

fn sum_cart_quantity(cart: &Value) -> i64 {
    cart.get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("quantity").and_then(Value::as_i64))
                .sum()
        })
        .unwrap_or(0)
}

fn valid_cookie_id(headers: &HeaderMap, name: &str) -> Option<String> {
    cookie_value(headers, name)
        .map(|value| value.trim().to_owned())
        .filter(|value| is_safe_path_segment(value))
}

fn is_safe_path_segment(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn wants_json(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|accept| {
            accept.split(',').any(|part| {
                part.split(';')
                    .next()
                    .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
            })
        })
}

fn cart_mutation_response(
    json_requested: bool,
    country: &str,
    headers: HeaderMap,
    api_response: StoreApiResponse,
) -> Response {
    if api_response.status.is_success() {
        if json_requested {
            return (StatusCode::OK, headers, Json(api_response.body)).into_response();
        }
        return redirect_to_cart(country, headers);
    }

    if api_response.status.is_client_error() {
        if json_requested {
            return (api_response.status, headers, Json(api_response.body)).into_response();
        }
        return (api_response.status, headers).into_response();
    }

    tracing::error!(status = %api_response.status, "store api cart mutation failed");
    (StatusCode::INTERNAL_SERVER_ERROR, headers).into_response()
}

fn missing_cart_response(json_requested: bool, country: &str, clear_cookie: bool) -> Response {
    let mut headers = private_headers();
    if clear_cookie {
        if let Ok(cookie) = clear_host_cookie(CART_COOKIE) {
            headers.insert(header::SET_COOKIE, cookie);
        }
    }
    if json_requested {
        return (
            StatusCode::NOT_FOUND,
            headers,
            Json(json!({ "type": "not_found", "message": "Cart not found" })),
        )
            .into_response();
    }
    redirect_to_cart(country, headers)
}

fn missing_line_response(json_requested: bool, country: &str) -> Response {
    let headers = private_headers();
    if json_requested {
        return (
            StatusCode::NOT_FOUND,
            headers,
            Json(json!({ "type": "not_found", "message": "Line item not found" })),
        )
            .into_response();
    }
    redirect_to_cart(country, headers)
}

fn bad_request(json_requested: bool, message: &str) -> Response {
    if json_requested {
        (
            StatusCode::BAD_REQUEST,
            private_headers(),
            Json(json!({ "type": "invalid_data", "message": message })),
        )
            .into_response()
    } else {
        (StatusCode::BAD_REQUEST, private_headers()).into_response()
    }
}

fn redirect_to_cart(country: &str, mut headers: HeaderMap) -> Response {
    let target = format!("/{}/cart", country.to_ascii_lowercase());
    let location = match HeaderValue::from_str(&target) {
        Ok(value) => value,
        Err(error) => return internal_error(error),
    };
    headers.insert(header::LOCATION, location);
    (StatusCode::SEE_OTHER, headers).into_response()
}

fn internal_error(error: impl std::fmt::Display) -> Response {
    tracing::error!(%error, "cart storefront request failed");
    (StatusCode::INTERNAL_SERVER_ERROR, private_headers()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get as axum_get;
    use stheno_api_core::{Tier, TierConfig};

    #[test]
    fn sums_cart_quantities_and_handles_missing_items() {
        let cart = json!({
            "items": [
                { "id": "li_1", "quantity": 2 },
                { "id": "li_2", "quantity": 3 }
            ]
        });
        assert_eq!(sum_cart_quantity(&cart), 5);
        assert_eq!(sum_cart_quantity(&json!({})), 0);
    }

    #[test]
    fn detects_json_accept_header() {
        let mut headers = HeaderMap::new();
        assert!(!wants_json(&headers));

        headers.insert(header::ACCEPT, HeaderValue::from_static("text/html"));
        assert!(!wants_json(&headers));

        headers.insert(
            header::ACCEPT,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        assert!(wants_json(&headers));

        headers.insert(
            header::ACCEPT,
            HeaderValue::from_static("text/html, application/json"),
        );
        assert!(wants_json(&headers));
    }

    #[test]
    fn normalizes_delete_response_parent_into_cart_envelope() {
        let deleted = json!({
            "id": "li_1",
            "object": "line-item",
            "deleted": true,
            "parent": { "id": "cart_1", "items": [] }
        });
        assert_eq!(
            normalize_delete_cart_response(deleted),
            json!({ "cart": { "id": "cart_1", "items": [] } })
        );
    }

    #[tokio::test]
    async fn load_cart_for_page_returns_null_without_cookie_or_on_404() {
        let store_router = Router::new().route(
            "/store/carts/cart_ok",
            axum_get(|| async { Json(json!({ "cart": { "id": "cart_ok", "items": [] } })) }),
        );
        let store_api = StoreApi::new(store_router);
        let entitlements = Arc::new(
            TierConfig::from_toml(include_str!("../../../../config/tiers.toml"))
                .expect("tier config")
                .resolve(Tier::Pro, &Default::default())
                .expect("pro entitlements"),
        );

        let empty_headers = HeaderMap::new();
        assert_eq!(
            load_cart_for_page(&store_api, &empty_headers, &entitlements)
                .await
                .expect("no cookie"),
            Value::Null
        );

        let mut missing_headers = HeaderMap::new();
        missing_headers.insert(
            header::COOKIE,
            HeaderValue::from_static("__Host-stheno-cart=cart_missing"),
        );
        assert_eq!(
            load_cart_for_page(&store_api, &missing_headers, &entitlements)
                .await
                .expect("404 cart"),
            Value::Null
        );

        let mut valid_headers = HeaderMap::new();
        valid_headers.insert(
            header::COOKIE,
            HeaderValue::from_static("__Host-stheno-cart=cart_ok"),
        );
        assert_eq!(
            load_cart_for_page(&store_api, &valid_headers, &entitlements)
                .await
                .expect("200 cart"),
            json!({ "id": "cart_ok", "items": [] })
        );
    }
}
