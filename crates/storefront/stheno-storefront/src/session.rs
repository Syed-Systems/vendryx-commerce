//! Shopper session cookies, same-origin CSRF checks, and account form routes.

use crate::{cache, region, store_api::StoreApi};
use axum::{
    extract::{Extension, Form, Path, Request, State},
    http::{header, uri::Authority, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use stheno_api_core::{Entitlements, Feature};
use stheno_region::RegionService;
use stheno_types::Error;
use url::Url;

/// Host-scoped HttpOnly cookie holding the authenticated shopper's access JWT.
pub const SHOPPER_COOKIE: &str = "__Host-stheno-shopper";

/// Host-scoped HttpOnly cookie holding the active cart identifier.
pub const CART_COOKIE: &str = "__Host-stheno-cart";

/// Matches `stheno-auth`'s default access token lifetime (`jwt_expiration_secs`).
const SHOPPER_SESSION_TTL_SECS: i64 = 3600;

/// Dependencies required by storefront shopper session handlers.
#[derive(Clone)]
pub struct SessionState {
    pub store_api: StoreApi,
    pub region_service: Arc<RegionService>,
}

#[derive(Debug, Deserialize)]
struct LoginForm {
    #[serde(default)]
    email: String,
    #[serde(default)]
    password: String,
}

#[derive(Debug, Deserialize)]
struct RegisterForm {
    #[serde(default)]
    email: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    first_name: String,
    #[serde(default)]
    last_name: String,
}

/// Mounts the shopper sign-in, registration, and sign-out form POST handlers.
pub fn session_router(state: SessionState) -> Router {
    Router::new()
        .route("/{country}/account/login", post(login))
        .route("/{country}/account/register", post(register))
        .route("/{country}/account/logout", post(logout))
        .layer(middleware::from_fn(require_same_origin_post))
        .with_state(state)
}

/// Reads the first non-empty cookie value matching `name` across all `Cookie` headers.
pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }

    headers.get_all(header::COOKIE).iter().find_map(|header| {
        header.to_str().ok().and_then(|cookies| {
            cookies.split(';').find_map(|cookie| {
                let (cookie_name, cookie_value) = cookie.trim().split_once('=')?;
                let trimmed_value = cookie_value.trim();
                (cookie_name.trim() == name && !trimmed_value.is_empty())
                    .then(|| trimmed_value.to_owned())
            })
        })
    })
}

/// Builds a host-scoped, HttpOnly, Secure, SameSite=Lax `Set-Cookie` header value.
pub fn build_host_cookie(name: &str, value: &str, max_age_secs: i64) -> Result<HeaderValue, Error> {
    if name.is_empty() || name.contains([';', '=']) || value.contains(';') {
        return Err(Error::Invalid {
            code: "invalid_cookie",
            message: "Cookie name or value contains forbidden characters".to_owned(),
            field: None,
        });
    }

    let max_age = max_age_secs.max(0);
    HeaderValue::from_str(&format!(
        "{name}={value}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={max_age}"
    ))
    .map_err(|_| Error::Invalid {
        code: "invalid_cookie",
        message: "Cookie contains invalid header characters".to_owned(),
        field: None,
    })
}

/// Builds a clearing `Set-Cookie` header value (`Max-Age=0`) for a host-scoped cookie.
pub fn clear_host_cookie(name: &str) -> Result<HeaderValue, Error> {
    build_host_cookie(name, "", 0)
}

/// Verifies that a state-changing POST originates from the same host as the request.
pub fn verify_same_origin_post(headers: &HeaderMap) -> Result<(), StatusCode> {
    if headers.get_all(header::HOST).iter().count() != 1 {
        return Err(StatusCode::FORBIDDEN);
    }

    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(StatusCode::FORBIDDEN)?;
    if host.contains('@') {
        return Err(StatusCode::FORBIDDEN);
    }
    let request_authority = host
        .parse::<Authority>()
        .map_err(|_| StatusCode::FORBIDDEN)?;

    if headers.get_all(header::ORIGIN).iter().count() > 1 {
        return Err(StatusCode::FORBIDDEN);
    }

    let origin = match headers.get(header::ORIGIN) {
        Some(value) => {
            let raw = value.to_str().map_err(|_| StatusCode::FORBIDDEN)?.trim();
            if raw.is_empty() {
                return Err(StatusCode::FORBIDDEN);
            }
            if raw.eq_ignore_ascii_case("null") {
                None
            } else {
                Some(raw)
            }
        }
        None => None,
    };

    if let Some(origin) = origin {
        return if matches_request_host(origin, &request_authority, true) {
            Ok(())
        } else {
            Err(StatusCode::FORBIDDEN)
        };
    }

    if headers.get_all(header::REFERER).iter().count() != 1 {
        return Err(StatusCode::FORBIDDEN);
    }

    let referer = headers
        .get(header::REFERER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(StatusCode::FORBIDDEN)?;

    if matches_request_host(referer, &request_authority, false) {
        Ok(())
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

fn matches_request_host(
    raw_url: &str,
    request_authority: &Authority,
    require_origin_shape: bool,
) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    if require_origin_shape
        && (!matches!(parsed.path(), "" | "/")
            || parsed.query().is_some()
            || parsed.fragment().is_some())
    {
        return false;
    }
    let Some(url_host) = parsed.host_str() else {
        return false;
    };
    if !url_host.eq_ignore_ascii_case(request_authority.host()) {
        return false;
    }

    parsed.port() == request_authority.port_u16()
        || (parsed.port().is_none()
            && request_authority.port_u16() == parsed.port_or_known_default())
}

async fn require_same_origin_post(request: Request, next: Next) -> Response {
    if let Err(status) = verify_same_origin_post(request.headers()) {
        return (status, cache::private_headers()).into_response();
    }
    next.run(request).await
}

async fn login(
    State(state): State<SessionState>,
    Path(country): Path<String>,
    entitlements: Option<Extension<Arc<Entitlements>>>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    let entitlements = match ensure_buyer_account_region(&state, &country, entitlements).await {
        Ok(entitlements) => entitlements,
        Err(response) => return *response,
    };

    let failure_redirect = format!("/{country}/account?error=login");
    let email = form.email.trim();
    let token = match authenticate_shopper(
        &state.store_api,
        &entitlements,
        email,
        &form.password,
        &failure_redirect,
    )
    .await
    {
        Ok(token) => token,
        Err(response) => return *response,
    };

    let cookie = match build_host_cookie(SHOPPER_COOKIE, &token, token_max_age(&token)) {
        Ok(cookie) => cookie,
        Err(err) => return internal_error(err),
    };

    associate_cart_best_effort(&state.store_api, &entitlements, &headers, &token, None).await;
    redirect_see_other(&format!("/{country}/account"), Some(cookie))
}

async fn register(
    State(state): State<SessionState>,
    Path(country): Path<String>,
    entitlements: Option<Extension<Arc<Entitlements>>>,
    headers: HeaderMap,
    Form(form): Form<RegisterForm>,
) -> Response {
    let entitlements = match ensure_buyer_account_region(&state, &country, entitlements).await {
        Ok(entitlements) => entitlements,
        Err(response) => return *response,
    };

    let failure_redirect = format!("/{country}/account?error=register");
    let email = form.email.trim();
    if email.is_empty() || form.password.is_empty() {
        return redirect_see_other(&failure_redirect, None);
    }

    let register_response = match state
        .store_api
        .call_with_entitlements(
            Method::POST,
            "/auth/customer/emailpass/register",
            Some(json!({
                "email": email,
                "password": form.password,
            })),
            None,
            &entitlements,
        )
        .await
    {
        Ok(response) => response,
        Err(_) => return redirect_see_other(&failure_redirect, None),
    };

    if register_response.status == StatusCode::TOO_MANY_REQUESTS {
        return rate_limited_response(register_response.body);
    }
    if !register_response.status.is_success() {
        return redirect_see_other(&failure_redirect, None);
    }
    let Some(register_token) = register_response
        .body
        .get("token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
    else {
        return redirect_see_other(&failure_redirect, None);
    };

    let customer_response = match state
        .store_api
        .call_with_entitlements(
            Method::POST,
            "/store/customers",
            Some(json!({
                "first_name": non_empty_trimmed(&form.first_name),
                "last_name": non_empty_trimmed(&form.last_name),
            })),
            Some(register_token),
            &entitlements,
        )
        .await
    {
        Ok(response) if response.status.is_success() => response,
        _ => return redirect_see_other(&failure_redirect, None),
    };

    let customer_hint = extract_customer_identity(&customer_response.body);

    let session_token = match authenticate_shopper(
        &state.store_api,
        &entitlements,
        email,
        &form.password,
        &failure_redirect,
    )
    .await
    {
        Ok(token) => token,
        Err(response) => return *response,
    };

    let cookie = match build_host_cookie(
        SHOPPER_COOKIE,
        &session_token,
        token_max_age(&session_token),
    ) {
        Ok(cookie) => cookie,
        Err(err) => return internal_error(err),
    };

    associate_cart_best_effort(
        &state.store_api,
        &entitlements,
        &headers,
        &session_token,
        customer_hint,
    )
    .await;

    redirect_see_other(&format!("/{country}/account"), Some(cookie))
}

async fn logout(
    State(state): State<SessionState>,
    Path(country): Path<String>,
    entitlements: Option<Extension<Arc<Entitlements>>>,
) -> Response {
    if let Err(response) = ensure_buyer_account_region(&state, &country, entitlements).await {
        return *response;
    }

    let cleared = match clear_host_cookie(SHOPPER_COOKIE) {
        Ok(cookie) => cookie,
        Err(err) => return internal_error(err),
    };

    redirect_see_other(&format!("/{country}"), Some(cleared))
}

async fn ensure_buyer_account_region(
    state: &SessionState,
    country: &str,
    entitlements: Option<Extension<Arc<Entitlements>>>,
) -> Result<Arc<Entitlements>, Box<Response>> {
    let Some(Extension(entitlements)) = entitlements else {
        return Err(Box::new(not_found()));
    };
    if !entitlements.has(Feature::BuyerAccounts) {
        return Err(Box::new(not_found()));
    }

    match region::resolve_region(&state.region_service, country).await {
        Ok(Some(_)) => Ok(entitlements),
        Ok(None) => Err(Box::new(not_found())),
        Err(err) => Err(Box::new(internal_error(err))),
    }
}

async fn authenticate_shopper(
    store_api: &StoreApi,
    entitlements: &Arc<Entitlements>,
    email: &str,
    password: &str,
    failure_redirect: &str,
) -> Result<String, Box<Response>> {
    let response = store_api
        .call_with_entitlements(
            Method::POST,
            "/auth/customer/emailpass",
            Some(json!({
                "email": email,
                "password": password,
            })),
            None,
            entitlements,
        )
        .await
        .map_err(|_| Box::new(redirect_see_other(failure_redirect, None)))?;

    if response.status == StatusCode::TOO_MANY_REQUESTS {
        return Err(Box::new(rate_limited_response(response.body)));
    }
    if !response.status.is_success() {
        return Err(Box::new(redirect_see_other(failure_redirect, None)));
    }

    response
        .body
        .get("token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| Box::new(redirect_see_other(failure_redirect, None)))
}

async fn associate_cart_best_effort(
    store_api: &StoreApi,
    entitlements: &Arc<Entitlements>,
    headers: &HeaderMap,
    token: &str,
    customer_hint: Option<(String, Option<String>)>,
) {
    let Some(cart_id) = cookie_value(headers, CART_COOKIE) else {
        return;
    };

    let customer = match customer_hint {
        Some(hint) => Some(hint),
        None => match store_api
            .call_with_entitlements(
                Method::GET,
                "/store/customers/me",
                None,
                Some(token),
                entitlements,
            )
            .await
        {
            Ok(res) if res.status.is_success() => extract_customer_identity(&res.body),
            _ => None,
        },
    };

    let mut payload = serde_json::Map::new();
    if let Some((customer_id, email)) = customer {
        payload.insert("customer_id".to_owned(), Value::String(customer_id));
        if let Some(email) = email {
            payload.insert("email".to_owned(), Value::String(email));
        }
    }

    let _ = store_api
        .call_with_entitlements(
            Method::POST,
            &format!("/store/carts/{cart_id}/customer"),
            Some(Value::Object(payload)),
            Some(token),
            entitlements,
        )
        .await;
}

fn extract_customer_identity(body: &Value) -> Option<(String, Option<String>)> {
    let customer = body.get("customer")?;
    let id = customer.get("id").and_then(Value::as_str)?.to_owned();
    let email = customer
        .get("email")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Some((id, email))
}

fn non_empty_trimmed(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn token_max_age(token: &str) -> i64 {
    let mut parts = token.split('.');
    let (Some(_header), Some(payload), Some(_sig), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return SHOPPER_SESSION_TTL_SECS;
    };

    let Ok(bytes) = URL_SAFE_NO_PAD.decode(payload) else {
        return SHOPPER_SESSION_TTL_SECS;
    };
    let Ok(claims) = serde_json::from_slice::<Value>(&bytes) else {
        return SHOPPER_SESSION_TTL_SECS;
    };
    let Some(exp) = claims.get("exp").and_then(Value::as_i64) else {
        return SHOPPER_SESSION_TTL_SECS;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default();
    exp.saturating_sub(now).max(0)
}

fn redirect_see_other(location: &str, cookie: Option<HeaderValue>) -> Response {
    let location = match HeaderValue::from_str(location) {
        Ok(value) => value,
        Err(err) => return internal_error(err),
    };
    let mut headers = cache::private_headers();
    headers.insert(header::LOCATION, location);
    if let Some(cookie) = cookie {
        headers.insert(header::SET_COOKIE, cookie);
    }
    (StatusCode::SEE_OTHER, headers).into_response()
}

fn rate_limited_response(body: Value) -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        cache::private_headers(),
        Json(body),
    )
        .into_response()
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, cache::private_headers()).into_response()
}

fn internal_error<E: std::fmt::Display>(err: E) -> Response {
    tracing::error!(error = %err, "storefront session handler failed");
    (StatusCode::INTERNAL_SERVER_ERROR, cache::private_headers()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{header, HeaderMap, HeaderValue, StatusCode};

    #[test]
    fn cookie_value_parses_single_multiple_and_empty_cookies() {
        let mut headers = HeaderMap::new();
        headers.append(header::COOKIE, HeaderValue::from_static("first=1; empty="));
        headers.append(
            header::COOKIE,
            HeaderValue::from_static("__Host-stheno-shopper=tok=123; tail=abc"),
        );

        assert_eq!(
            cookie_value(&headers, SHOPPER_COOKIE).as_deref(),
            Some("tok=123")
        );
        assert_eq!(cookie_value(&headers, "first").as_deref(), Some("1"));
        assert_eq!(cookie_value(&headers, "empty"), None);
        assert_eq!(cookie_value(&headers, "missing"), None);
        assert_eq!(cookie_value(&headers, ""), None);
    }

    #[test]
    fn build_and_clear_host_cookies_carry_security_attributes() {
        let built = build_host_cookie(SHOPPER_COOKIE, "jwt-abc", 900)
            .expect("valid host cookie")
            .to_str()
            .expect("utf8 cookie")
            .to_owned();
        assert_eq!(
            built,
            "__Host-stheno-shopper=jwt-abc; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=900"
        );

        let cleared = clear_host_cookie(SHOPPER_COOKIE)
            .expect("valid clear cookie")
            .to_str()
            .expect("utf8 cookie")
            .to_owned();
        assert_eq!(
            cleared,
            "__Host-stheno-shopper=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0"
        );

        assert!(build_host_cookie(SHOPPER_COOKIE, "bad;value", 900).is_err());
    }

    fn post_headers(host: Option<&str>, origin: Option<&str>, referer: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let Some(host) = host {
            headers.insert(header::HOST, HeaderValue::from_str(host).expect("host"));
        }
        if let Some(origin) = origin {
            headers.insert(
                header::ORIGIN,
                HeaderValue::from_str(origin).expect("origin"),
            );
        }
        if let Some(referer) = referer {
            headers.insert(
                header::REFERER,
                HeaderValue::from_str(referer).expect("referer"),
            );
        }
        headers
    }

    #[test]
    fn verify_same_origin_post_rejects_missing_and_mismatched_origins() {
        assert_eq!(
            verify_same_origin_post(&post_headers(Some("shop.example.test"), None, None)),
            Err(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            verify_same_origin_post(&post_headers(
                Some("shop.example.test"),
                Some("https://evil.example.test"),
                None,
            )),
            Err(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            verify_same_origin_post(&post_headers(
                Some("shop.example.test:9000"),
                Some("https://shop.example.test:8000"),
                None,
            )),
            Err(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            verify_same_origin_post(&post_headers(None, Some("https://shop.example.test"), None,)),
            Err(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            verify_same_origin_post(&post_headers(
                Some("shop.example.test"),
                None,
                Some("https://evil.example.test/login"),
            )),
            Err(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            verify_same_origin_post(&post_headers(
                Some("shop.example.test"),
                None,
                Some("not a url"),
            )),
            Err(StatusCode::FORBIDDEN)
        );
    }

    #[test]
    fn verify_same_origin_post_accepts_matching_origin_or_referer() {
        assert_eq!(
            verify_same_origin_post(&post_headers(
                Some("shop.example.test"),
                Some("https://shop.example.test"),
                None,
            )),
            Ok(())
        );
        assert_eq!(
            verify_same_origin_post(&post_headers(
                Some("127.0.0.1:9000"),
                Some("http://127.0.0.1:9000"),
                None,
            )),
            Ok(())
        );
        assert_eq!(
            verify_same_origin_post(&post_headers(
                Some("shop.example.test"),
                None,
                Some("https://shop.example.test/us/account?tab=login"),
            )),
            Ok(())
        );
    }

    #[test]
    fn token_max_age_reads_jwt_exp_or_falls_back_to_default_ttl() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_secs() as i64;
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256"}"#);
        let payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"exp":{}}}"#, now + 1200).as_bytes());
        let jwt = format!("{header}.{payload}.sig");

        let ttl = token_max_age(&jwt);
        assert!((1190..=1200).contains(&ttl), "unexpected ttl: {ttl}");
        assert_eq!(token_max_age("opaque-token"), SHOPPER_SESSION_TTL_SECS);
    }
}
