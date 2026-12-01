use crate::{
    assets, cache, cart, filters, loaders, region, render, seo, session, store_api::StoreApi,
    themes, tokens,
};
use axum::{
    extract::{Extension, OriginalUri, Path, Query, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
    Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use loaders::{LoaderContext, LoaderError};
use minijinja::{
    context,
    value::{Serde, Value},
    AutoEscape, Environment,
};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Arc;
use stheno_api_core::entitlements::Entitlements;
use stheno_api_store::product_expand::StoreProduct;
use stheno_store::{BrandingDTO, StoreService};
use themes::{LoadedTheme, ThemeRegistry};

/// Dependencies used to serve storefront routes for the current tenant.
pub struct StorefrontContext {
    pub store_service: Arc<StoreService>,
    pub loaders: LoaderContext,
    pub store_api: Option<StoreApi>,
}

struct RouterState {
    ctx: StorefrontContext,
    registry: Arc<ThemeRegistry>,
    environments: BTreeMap<String, Environment<'static>>,
}

/// Routes served inside the engine's tenant layer.
pub fn storefront_router(ctx: StorefrontContext) -> Router {
    storefront_router_with_registry(ctx, Arc::new(ThemeRegistry::load_configured()))
}

/// Shares the installed theme catalog with the admin Appearance API.
pub fn storefront_router_with_registry(
    ctx: StorefrontContext,
    registry: Arc<ThemeRegistry>,
) -> Router {
    let mut environments = BTreeMap::new();
    for id in registry.ids() {
        if let Some(theme) = registry.get(&id) {
            let mut environment = render::environment(theme.directory());
            filters::register(
                &mut environment,
                Arc::clone(&registry),
                &id,
                Default::default(),
            );
            environments.insert(id, environment);
        }
    }
    let store_api = ctx.store_api.clone();
    let region_service = Arc::clone(&ctx.loaders.region_service);
    let seo_state = seo::SeoState {
        store_service: Arc::clone(&ctx.store_service),
        loaders: ctx.loaders.clone(),
    };
    let state = Arc::new(RouterState {
        ctx,
        environments,
        registry: Arc::clone(&registry),
    });

    let mut router = Router::new()
        .route("/", get(root_redirect))
        .route("/{country}", get(home))
        .route("/{country}/store", get(listing))
        .route("/{country}/categories/{*handle}", get(category))
        .route("/{country}/collections/{handle}", get(collection))
        .route("/{country}/products/{handle}", get(product))
        .route("/{country}/cart", get(cart_page))
        .route("/{country}/about", get(about_page))
        .route("/{country}/policies/{handle}", get(policy_page))
        .with_state(state)
        .merge(seo::seo_router(seo_state))
        .merge(assets::asset_router(registry));

    if let Some(store_api) = store_api {
        router = router
            .merge(session::session_router(session::SessionState {
                store_api: store_api.clone(),
                region_service: Arc::clone(&region_service),
            }))
            .merge(cart::cart_action_routes(cart::CartState {
                store_api,
                region_service,
            }));
    }

    router
}

#[derive(Deserialize)]
struct PageQuery {
    #[serde(default = "first_page")]
    page: usize,
}

fn first_page() -> usize {
    1
}

struct PageData {
    region: loaders::RegionData,
    title: Option<String>,
    description: Option<String>,
    body: Option<String>,
    products: Vec<StoreProduct>,
    product: Option<StoreProduct>,
    cart: JsonValue,
    pagination: serde_json::Value,
    listing_entity: Option<(&'static str, String)>,
    store_page_handle: Option<String>,
    canonical_url: Option<String>,
    og: Option<seo::OpenGraphMeta>,
    json_ld: Option<String>,
    is_private: bool,
}

impl PageData {
    fn listing(data: loaders::ProductListing, title: Option<String>) -> Self {
        let pagination = json!({
            "page": data.page,
            "page_size": data.page_size,
            "total": data.total,
            "has_previous": data.page > 1,
            "has_next": data.page.saturating_mul(data.page_size) < usize::try_from(data.total).unwrap_or_default(),
        });
        Self {
            region: data.region,
            title,
            description: None,
            body: None,
            products: data.products,
            product: None,
            cart: JsonValue::Null,
            pagination,
            listing_entity: None,
            store_page_handle: None,
            canonical_url: None,
            og: None,
            json_ld: None,
            is_private: false,
        }
    }

    fn product(region: loaders::RegionData, product: StoreProduct) -> Self {
        Self {
            region,
            title: Some(product.product.title.clone()),
            description: product.product.description.clone(),
            body: None,
            products: Vec::new(),
            product: Some(product),
            cart: JsonValue::Null,
            pagination: serde_json::Value::Null,
            listing_entity: None,
            store_page_handle: None,
            canonical_url: None,
            og: None,
            json_ld: None,
            is_private: false,
        }
    }

    fn store_page(
        region: loaders::RegionData,
        title: String,
        body: String,
        handle: String,
    ) -> Self {
        Self {
            region,
            title: Some(title),
            description: None,
            body: Some(body),
            products: Vec::new(),
            product: None,
            cart: JsonValue::Null,
            pagination: serde_json::Value::Null,
            listing_entity: None,
            store_page_handle: Some(handle),
            canonical_url: None,
            og: None,
            json_ld: None,
            is_private: false,
        }
    }

    fn cart(region: loaders::RegionData, cart: JsonValue) -> Self {
        Self {
            region,
            title: Some("Cart".to_owned()),
            description: None,
            body: None,
            products: Vec::new(),
            product: None,
            cart,
            pagination: serde_json::Value::Null,
            listing_entity: None,
            store_page_handle: None,
            canonical_url: None,
            og: None,
            json_ld: None,
            is_private: true,
        }
    }
}

async fn root_redirect(State(state): State<Arc<RouterState>>, headers: HeaderMap) -> Response {
    let cf_ipcountry = headers
        .get("cf-ipcountry")
        .and_then(|value| value.to_str().ok());
    match region::resolve_root_country(&state.ctx.loaders.region_service, cf_ipcountry).await {
        Ok(Some(country)) => {
            let location = match HeaderValue::from_str(&format!("/{country}")) {
                Ok(value) => value,
                Err(error) => return internal_error(error),
            };
            let mut response_headers = cache::private_headers();
            response_headers.insert(header::LOCATION, location);
            (StatusCode::TEMPORARY_REDIRECT, response_headers).into_response()
        }
        Ok(None) => (StatusCode::SERVICE_UNAVAILABLE, cache::private_headers()).into_response(),
        Err(error) => internal_error(error),
    }
}

async fn home(
    State(state): State<Arc<RouterState>>,
    Path(country): Path<String>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    if region::is_file_like_segment(&country) {
        return not_found();
    }
    if state.environments.is_empty() {
        return match loaders::resolve_region(&state.ctx.loaders, &country).await {
            Ok(_) => skeleton(&state.ctx).await,
            Err(error) => loader_response(&state, uri.path(), &entitlements, error).await,
        };
    }
    match loaders::load_home(&state.ctx.loaders, &country).await {
        Ok(data) => {
            render_page(
                &state,
                uri.path(),
                &headers,
                &entitlements,
                "index",
                PageData::listing(data, None),
            )
            .await
        }
        Err(error) => loader_response(&state, uri.path(), &entitlements, error).await,
    }
}

async fn listing(
    State(state): State<Arc<RouterState>>,
    Path(country): Path<String>,
    Query(query): Query<PageQuery>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    if region::is_file_like_segment(&country) {
        return not_found();
    }
    if state.environments.is_empty() {
        return not_found();
    }
    match loaders::load_listing(&state.ctx.loaders, &country, query.page).await {
        Ok(data) => {
            render_page(
                &state,
                uri.path(),
                &headers,
                &entitlements,
                "collection",
                PageData::listing(data, Some("Shop".to_owned())),
            )
            .await
        }
        Err(error) => loader_response(&state, uri.path(), &entitlements, error).await,
    }
}

async fn category(
    State(state): State<Arc<RouterState>>,
    Path((country, handle)): Path<(String, String)>,
    Query(query): Query<PageQuery>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    if region::is_file_like_segment(&country) {
        return not_found();
    }
    if state.environments.is_empty() {
        return not_found();
    }
    match loaders::load_category_listing(&state.ctx.loaders, &country, &handle, query.page).await {
        Ok(data) => {
            let mut page = PageData::listing(data.listing, Some(data.category.name));
            page.listing_entity = Some(("category", data.category.id.to_string()));
            render_page(
                &state,
                uri.path(),
                &headers,
                &entitlements,
                "collection",
                page,
            )
            .await
        }
        Err(error) => loader_response(&state, uri.path(), &entitlements, error).await,
    }
}

async fn collection(
    State(state): State<Arc<RouterState>>,
    Path((country, handle)): Path<(String, String)>,
    Query(query): Query<PageQuery>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    if region::is_file_like_segment(&country) {
        return not_found();
    }
    if state.environments.is_empty() {
        return not_found();
    }
    match loaders::load_collection_listing(&state.ctx.loaders, &country, &handle, query.page).await
    {
        Ok(data) => {
            let mut page = PageData::listing(data.listing, Some(data.collection.title));
            page.listing_entity = Some(("collection", data.collection.id));
            render_page(
                &state,
                uri.path(),
                &headers,
                &entitlements,
                "collection",
                page,
            )
            .await
        }
        Err(error) => loader_response(&state, uri.path(), &entitlements, error).await,
    }
}

async fn product(
    State(state): State<Arc<RouterState>>,
    Path((country, handle)): Path<(String, String)>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    if region::is_file_like_segment(&country) {
        return not_found();
    }
    if state.environments.is_empty() {
        return not_found();
    }
    match loaders::load_product(&state.ctx.loaders, &country, &handle).await {
        Ok(data) => {
            render_page(
                &state,
                uri.path(),
                &headers,
                &entitlements,
                "product",
                PageData::product(data.region, data.product),
            )
            .await
        }
        Err(error) => loader_response(&state, uri.path(), &entitlements, error).await,
    }
}

async fn cart_page(
    State(state): State<Arc<RouterState>>,
    Path(country): Path<String>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    if region::is_file_like_segment(&country) {
        return not_found();
    }
    if state.environments.is_empty() {
        return not_found();
    }
    let Some(store_api) = &state.ctx.store_api else {
        return not_found();
    };
    let region_data = match loaders::resolve_region(&state.ctx.loaders, &country).await {
        Ok(region_data) => region_data,
        Err(error) => return loader_response(&state, uri.path(), &entitlements, error).await,
    };
    let cart_json = match cart::load_cart_for_page(store_api, &headers, &entitlements).await {
        Ok(cart) => cart,
        Err(error) => return internal_error(error),
    };
    render_page(
        &state,
        uri.path(),
        &headers,
        &entitlements,
        "cart",
        PageData::cart(region_data, cart_json),
    )
    .await
}

async fn about_page(
    State(state): State<Arc<RouterState>>,
    Path(country): Path<String>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    render_store_page(
        &state,
        &country,
        "about",
        &headers,
        &entitlements,
        uri.path(),
    )
    .await
}

async fn policy_page(
    State(state): State<Arc<RouterState>>,
    Path((country, handle)): Path<(String, String)>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    render_store_page(
        &state,
        &country,
        &handle,
        &headers,
        &entitlements,
        uri.path(),
    )
    .await
}

async fn render_store_page(
    state: &RouterState,
    country: &str,
    handle: &str,
    headers: &HeaderMap,
    entitlements: &Entitlements,
    path: &str,
) -> Response {
    if region::is_file_like_segment(country) {
        return not_found();
    }
    if state.environments.is_empty() {
        return not_found();
    }
    let region_data = match loaders::resolve_region(&state.ctx.loaders, country).await {
        Ok(region_data) => region_data,
        Err(error) => return loader_response(state, path, entitlements, error).await,
    };
    let page = match state
        .ctx
        .store_service
        .get_published_store_page_by_handle(handle)
        .await
    {
        Ok(page) => page,
        Err(stheno_types::Error::NotFound { .. }) => {
            return render_not_found(state, path, entitlements).await;
        }
        Err(error) => return internal_error(error),
    };
    let sanitized_body = match stheno_store::sanitize_richtext(&page.body) {
        Ok(body) => body,
        Err(error) => return internal_error(error),
    };
    render_page(
        state,
        path,
        headers,
        entitlements,
        "page",
        PageData::store_page(region_data, page.title, sanitized_body, page.handle),
    )
    .await
}

async fn render_page(
    state: &RouterState,
    path: &str,
    request_headers: &HeaderMap,
    entitlements: &Entitlements,
    template: &str,
    mut page: PageData,
) -> Response {
    let active = match state.ctx.store_service.read_active_theme_setting().await {
        Ok(setting) => setting,
        Err(error) => return internal_error(error),
    };
    let selected = active.as_ref().and_then(|setting| {
        state
            .registry
            .get(&setting.theme_id)
            .map(|theme| (theme, &setting.values))
    });
    let defaults = JsonValue::Null;
    let Some((theme, values)) = selected.or_else(|| {
        state
            .registry
            .get("_starter")
            .map(|theme| (theme, &defaults))
    }) else {
        return if template == "index" {
            skeleton(&state.ctx).await
        } else {
            not_found()
        };
    };
    let Some(environment) = state.environments.get(theme.id()) else {
        return not_found();
    };
    let merged = tokens::merge(theme.manifest(), values);
    let css = tokens::style_block(theme.manifest(), &merged);
    let hash = STANDARD.encode(Sha256::digest(css.as_bytes()));
    let csp = match HeaderValue::from_str(&format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'sha256-{hash}'; img-src 'self' https:; object-src 'none'; base-uri 'self'; frame-ancestors 'none'"
    )) {
        Ok(value) => value,
        Err(error) => return internal_error(error),
    };
    let branding = match state.ctx.store_service.get_branding().await {
        Ok(branding) => branding,
        Err(error) => return internal_error(error),
    };
    let canonical = seo::canonical_url(request_headers, path);
    page.canonical_url = Some(canonical.clone());
    if !page.is_private {
        let store_name = branding.store_name.as_deref().unwrap_or_default();
        if template == "product" {
            if let Some(prod) = &page.product {
                page.og = Some(seo::OpenGraphMeta::product(prod, canonical.clone()));
                match seo::product_json_ld(prod, &page.region.currency_code, &canonical) {
                    Ok(ld) => page.json_ld = Some(ld),
                    Err(error) => return internal_error(error),
                }
            }
        } else if template == "collection" {
            let title = page.title.as_deref().unwrap_or(store_name);
            page.og = Some(seo::OpenGraphMeta::listing(
                title,
                page.description.as_deref(),
                canonical,
                branding.logo_url.as_deref(),
            ));
        } else if template == "page" {
            let title = page.title.as_deref().unwrap_or(store_name);
            page.og = Some(seo::OpenGraphMeta::store_page(
                title,
                page.description.as_deref(),
                canonical,
                branding.logo_url.as_deref(),
            ));
        } else {
            page.og = Some(seo::OpenGraphMeta::home(
                store_name,
                page.description.as_deref(),
                canonical,
                branding.logo_url.as_deref(),
            ));
        }
    }
    let mut headers = if page.is_private {
        cache::private_headers()
    } else {
        let tenant_id = match stheno_db::tenant::current() {
            Ok(id) => id,
            Err(error) => return internal_error(error),
        };
        let mut entities = vec![("region", page.region.id.as_str())];
        if let Some((kind, id)) = &page.listing_entity {
            entities.push((kind, id.as_str()));
        }
        if let Some(handle) = &page.store_page_handle {
            entities.push(("page", handle.as_str()));
        }
        entities.extend(
            page.products
                .iter()
                .chain(page.product.iter())
                .map(|product| ("product", product.product.handle.as_str())),
        );
        cache::page_headers(
            &tenant_id,
            &entities,
            template != "product" && template != "page",
        )
    };
    headers.insert(HeaderName::from_static("content-security-policy"), csp);
    match render_template(
        environment,
        theme,
        &merged,
        branding,
        PageTemplate {
            path,
            plan: entitlements.tier().as_str(),
            name: template,
            data: page,
        },
        css,
    ) {
        Ok(html) => (headers, Html(html)).into_response(),
        Err(error) => internal_error(error),
    }
}

struct PageTemplate<'a> {
    path: &'a str,
    plan: &'a str,
    name: &'a str,
    data: PageData,
}

fn render_template(
    environment: &Environment<'_>,
    theme: &LoadedTheme,
    values: &serde_json::Map<String, JsonValue>,
    branding: BrandingDTO,
    source: PageTemplate<'_>,
    css: String,
) -> Result<String, minijinja::Error> {
    let PageTemplate {
        path,
        plan,
        name: template,
        data: page,
    } = source;
    let country = page.region.country_code.to_ascii_lowercase();
    let product_prefix = format!("/{country}/products/");
    let product_url = Value::from_function(move |handle: String| {
        let encoded: String = url::form_urlencoded::byte_serialize(handle.as_bytes()).collect();
        format!(
            "{product_prefix}{}",
            encoded.replace('+', "%20").replace('.', "%2E")
        )
    });
    let path_for_page = path.to_owned();
    let page_url = Value::from_function(move |page: usize| format!("{path_for_page}?page={page}"));
    let (settings, sections) = tokens::template_objects(theme.manifest(), values, template);
    let store_name = branding.store_name.unwrap_or_default();
    environment
        .get_template(&format!("{template}.html.j2"))
        .and_then(|template| {
            template.render(context! {
                store => context! {
                    name => &store_name,
                    logo => branding.logo_url,
                    plan,
                    locale => "en",
                    currency => &page.region.currency_code,
                },
                routes => context! {
                    home => format!("/{country}"),
                    listing => format!("/{country}/store"),
                    cart => format!("/{country}/cart"),
                    cart_add => format!("/{country}/cart/add"),
                    cart_update => format!("/{country}/cart/update"),
                    cart_remove => format!("/{country}/cart/remove"),
                    product => product_url,
                    page => page_url,
                },
                page => context! {
                    title => page.title.as_deref().unwrap_or(&store_name),
                    description => page.description,
                    body => page.body.map(Value::from_safe_string),
                    canonical => page.canonical_url.as_deref().unwrap_or(path),
                    og => Serde(page.og),
                    json_ld => page.json_ld.map(Value::from_safe_string),
                },
                settings => Serde(settings),
                sections => Serde(sections),
                theme_styles => Value::from_safe_string(css),
                cart => Serde(page.cart),
                product => Serde(page.product),
                collection => context! { products => Serde(page.products), pagination => Serde(page.pagination) },
            })
        })
}

/// Renders an isolated home preview without reading or changing the active theme setting.
pub async fn preview_theme(
    ctx: &StorefrontContext,
    registry: Arc<ThemeRegistry>,
    theme_id: &str,
    values: &JsonValue,
    entitlements: &Entitlements,
) -> stheno_db::Result<String> {
    let theme = registry
        .get(theme_id)
        .ok_or_else(|| stheno_db::Error::NotFound {
            entity: "theme",
            id: theme_id.to_owned(),
        })?;
    let regions = ctx.loaders.region_service.list_regions().await?;
    let country = regions.iter().flat_map(|region| &region.countries).next();
    let page = if let Some(country) = country {
        let listing = loaders::load_home(&ctx.loaders, &country.iso_2)
            .await
            .map_err(|error| stheno_db::Error::Database(error.to_string()))?;
        PageData::listing(listing, None)
    } else {
        PageData {
            region: loaders::RegionData {
                id: String::new(),
                country_code: String::new(),
                currency_code: String::new(),
            },
            title: None,
            description: None,
            body: None,
            products: Vec::new(),
            product: None,
            cart: JsonValue::Null,
            pagination: JsonValue::Null,
            listing_entity: None,
            store_page_handle: None,
            canonical_url: None,
            og: None,
            json_ld: None,
            is_private: false,
        }
    };
    let path = format!("/{}", page.region.country_code);
    let mut environment = render::environment(theme.directory());
    filters::register(
        &mut environment,
        registry.clone(),
        theme_id,
        Default::default(),
    );
    let asset_registry = Arc::clone(&registry);
    let asset_theme = theme_id.to_owned();
    environment.add_filter("asset_url", move |path: String| {
        asset_registry
            .get(&asset_theme)
            .and_then(|theme| assets::preview_asset_url(theme, &path))
            .ok_or_else(|| {
                minijinja::Error::new(
                    minijinja::ErrorKind::InvalidOperation,
                    "invalid preview asset",
                )
            })
    });
    let branding = ctx.store_service.get_branding().await?;
    let merged = tokens::merge(theme.manifest(), values);
    let css = tokens::style_block(theme.manifest(), &merged);
    let mut html = render_template(
        &environment,
        theme,
        &merged,
        branding,
        PageTemplate {
            path: &path,
            plan: entitlements.tier().as_str(),
            name: "index",
            data: page,
        },
        css,
    )
    .map_err(|error| stheno_db::Error::Database(error.to_string()))?;

    let policy = "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline' data:; img-src https: data:; form-action 'none'; base-uri 'none'\">";
    if let Some(head) = html.to_ascii_lowercase().find("<head>") {
        html.insert_str(head + "<head>".len(), policy);
    }
    Ok(html)
}

async fn skeleton(ctx: &StorefrontContext) -> Response {
    let branding = match ctx.store_service.get_branding().await {
        Ok(branding) => branding,
        Err(error) => return internal_error(error),
    };
    let mut environment = Environment::new();
    environment.set_auto_escape_callback(|_| AutoEscape::Html);
    match environment.render_named_str(
        "index.html",
        "<!doctype html><title>{{ store.name }}</title><h1>{{ store.name }}</h1>",
        context! { store => context! { name => branding.store_name.unwrap_or_default() } },
    ) {
        Ok(html) => {
            let mut headers = cache::private_headers();
            headers.insert(
                HeaderName::from_static("content-security-policy"),
                HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"),
            );
            (headers, Html(html)).into_response()
        }
        Err(error) => internal_error(error),
    }
}

async fn loader_response(
    state: &RouterState,
    path: &str,
    entitlements: &Entitlements,
    error: LoaderError,
) -> Response {
    match error {
        LoaderError::NotFound { .. } => render_not_found(state, path, entitlements).await,
        LoaderError::Engine(error) => internal_error(error),
    }
}

async fn render_not_found(
    state: &RouterState,
    path: &str,
    entitlements: &Entitlements,
) -> Response {
    if state.environments.is_empty() {
        return not_found();
    }
    let Ok(active) = state.ctx.store_service.read_active_theme_setting().await else {
        return not_found();
    };
    let selected = active.as_ref().and_then(|setting| {
        state
            .registry
            .get(&setting.theme_id)
            .map(|theme| (theme, &setting.values))
    });
    let defaults = JsonValue::Null;
    let Some((theme, values)) = selected.or_else(|| {
        state
            .registry
            .get("_starter")
            .map(|theme| (theme, &defaults))
    }) else {
        return not_found();
    };
    let Some(environment) = state.environments.get(theme.id()) else {
        return not_found();
    };
    if environment.get_template("404.html.j2").is_err() {
        return not_found();
    }
    let Ok(branding) = state.ctx.store_service.get_branding().await else {
        return not_found();
    };
    let merged = tokens::merge(theme.manifest(), values);
    let css = tokens::style_block(theme.manifest(), &merged);
    let hash = STANDARD.encode(Sha256::digest(css.as_bytes()));
    let Ok(csp) = HeaderValue::from_str(&format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'sha256-{hash}'; img-src 'self' https:; object-src 'none'; base-uri 'self'; frame-ancestors 'none'"
    )) else {
        return not_found();
    };
    let mut headers = cache::private_headers();
    headers.insert(HeaderName::from_static("content-security-policy"), csp);
    let page = PageData {
        region: loaders::RegionData {
            id: String::new(),
            country_code: String::new(),
            currency_code: String::new(),
        },
        title: Some("Page not found".to_owned()),
        description: None,
        body: None,
        products: Vec::new(),
        product: None,
        cart: JsonValue::Null,
        pagination: JsonValue::Null,
        listing_entity: None,
        store_page_handle: None,
        canonical_url: None,
        og: None,
        json_ld: None,
        is_private: true,
    };
    match render_template(
        environment,
        theme,
        &merged,
        branding,
        PageTemplate {
            path,
            plan: entitlements.tier().as_str(),
            name: "404",
            data: page,
        },
        css,
    ) {
        Ok(html) => (StatusCode::NOT_FOUND, headers, Html(html)).into_response(),
        Err(_) => not_found(),
    }
}

fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        cache::private_headers(),
        Html("<!doctype html><title>Page not found</title><h1>Page not found</h1>"),
    )
        .into_response()
}

fn internal_error(error: impl std::fmt::Display) -> Response {
    tracing::error!(%error, "could not render storefront page");
    (StatusCode::INTERNAL_SERVER_ERROR, cache::private_headers()).into_response()
}
