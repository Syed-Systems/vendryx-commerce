use crate::{assets, cache, filters, loaders, render, themes, tokens};
use axum::{
    extract::{Extension, OriginalUri, Path, Query, State},
    http::{HeaderName, HeaderValue, StatusCode},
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
use serde_json::{json, Map};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;
use stheno_api_core::entitlements::Entitlements;
use stheno_api_store::product_expand::StoreProduct;
use stheno_store::StoreService;
use themes::ThemeRegistry;

/// Dependencies used to serve storefront routes for the current tenant.
pub struct StorefrontContext {
    pub store_service: Arc<StoreService>,
    pub loaders: LoaderContext,
}

struct StarterRenderer {
    environment: Environment<'static>,
    settings: Map<String, serde_json::Value>,
    style_block: Value,
    csp: HeaderValue,
}

struct RouterState {
    ctx: StorefrontContext,
    registry: Arc<ThemeRegistry>,
    starter: Option<StarterRenderer>,
}

/// Routes served inside the engine's tenant layer.
pub fn storefront_router(ctx: StorefrontContext) -> Router {
    let directory = std::env::var_os("STHENO_THEMES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("themes"));
    let registry = Arc::new(ThemeRegistry::load(&directory));
    // Phase 1 has one opt-in reference theme. Merchant theme selection is stored in Phase 2.
    let starter = registry.get("_starter").and_then(|theme| {
        let settings = tokens::merge(theme.manifest(), &json!({}));
        let css = tokens::style_block(theme.manifest(), &settings);
        let hash = STANDARD.encode(Sha256::digest(css.as_bytes()));
        let csp = HeaderValue::from_str(&format!(
            "default-src 'self'; script-src 'self'; style-src 'self' 'sha256-{hash}'; img-src 'self' https:; object-src 'none'; base-uri 'self'; frame-ancestors 'none'"
        )).ok()?;
        let mut environment = render::environment(theme.directory());
        filters::register(&mut environment, Arc::clone(&registry), "_starter", Default::default());
        Some(StarterRenderer {
            environment,
            settings,
            style_block: Value::from_safe_string(css),
            csp,
        })
    });
    let state = Arc::new(RouterState {
        ctx,
        starter,
        registry: Arc::clone(&registry),
    });

    Router::new()
        .route("/{country}", get(home))
        .route("/{country}/store", get(listing))
        .route("/{country}/categories/{*handle}", get(category))
        .route("/{country}/collections/{handle}", get(collection))
        .route("/{country}/products/{handle}", get(product))
        .with_state(state)
        .merge(assets::asset_router(registry))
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
    products: Vec<StoreProduct>,
    product: Option<StoreProduct>,
    pagination: serde_json::Value,
    listing_entity: Option<(&'static str, String)>,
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
            products: data.products,
            product: None,
            pagination,
            listing_entity: None,
        }
    }

    fn product(region: loaders::RegionData, product: StoreProduct) -> Self {
        Self {
            region,
            title: Some(product.product.title.clone()),
            description: product.product.description.clone(),
            products: Vec::new(),
            product: Some(product),
            pagination: serde_json::Value::Null,
            listing_entity: None,
        }
    }
}

async fn home(
    State(state): State<Arc<RouterState>>,
    Path(country): Path<String>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    if state.starter.is_none() {
        return match loaders::resolve_region(&state.ctx.loaders, &country).await {
            Ok(_) => skeleton(&state.ctx).await,
            Err(error) => loader_response(error),
        };
    }
    match loaders::load_home(&state.ctx.loaders, &country).await {
        Ok(data) => {
            render_page(
                &state,
                uri.path(),
                &entitlements,
                "index",
                PageData::listing(data, None),
            )
            .await
        }
        Err(error) => loader_response(error),
    }
}

async fn listing(
    State(state): State<Arc<RouterState>>,
    Path(country): Path<String>,
    Query(query): Query<PageQuery>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    if state.starter.is_none() {
        return not_found();
    }
    match loaders::load_listing(&state.ctx.loaders, &country, query.page).await {
        Ok(data) => {
            render_page(
                &state,
                uri.path(),
                &entitlements,
                "collection",
                PageData::listing(data, Some("Shop".to_owned())),
            )
            .await
        }
        Err(error) => loader_response(error),
    }
}

async fn category(
    State(state): State<Arc<RouterState>>,
    Path((country, handle)): Path<(String, String)>,
    Query(query): Query<PageQuery>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    if state.starter.is_none() {
        return not_found();
    }
    match loaders::load_category_listing(&state.ctx.loaders, &country, &handle, query.page).await {
        Ok(data) => {
            let mut page = PageData::listing(data.listing, Some(data.category.name));
            page.listing_entity = Some(("category", data.category.id.to_string()));
            render_page(&state, uri.path(), &entitlements, "collection", page).await
        }
        Err(error) => loader_response(error),
    }
}

async fn collection(
    State(state): State<Arc<RouterState>>,
    Path((country, handle)): Path<(String, String)>,
    Query(query): Query<PageQuery>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    if state.starter.is_none() {
        return not_found();
    }
    match loaders::load_collection_listing(&state.ctx.loaders, &country, &handle, query.page).await
    {
        Ok(data) => {
            let mut page = PageData::listing(data.listing, Some(data.collection.title));
            page.listing_entity = Some(("collection", data.collection.id));
            render_page(&state, uri.path(), &entitlements, "collection", page).await
        }
        Err(error) => loader_response(error),
    }
}

async fn product(
    State(state): State<Arc<RouterState>>,
    Path((country, handle)): Path<(String, String)>,
    Extension(entitlements): Extension<Arc<Entitlements>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    if state.starter.is_none() {
        return not_found();
    }
    match loaders::load_product(&state.ctx.loaders, &country, &handle).await {
        Ok(data) => {
            render_page(
                &state,
                uri.path(),
                &entitlements,
                "product",
                PageData::product(data.region, data.product),
            )
            .await
        }
        Err(error) => loader_response(error),
    }
}

async fn render_page(
    state: &RouterState,
    path: &str,
    entitlements: &Entitlements,
    template: &str,
    page: PageData,
) -> Response {
    let Some(starter) = &state.starter else {
        return not_found();
    };
    let Some(theme) = state.registry.get("_starter") else {
        return not_found();
    };
    let branding = match state.ctx.store_service.get_branding().await {
        Ok(branding) => branding,
        Err(error) => return internal_error(error),
    };
    let tenant_id = match stheno_db::tenant::current() {
        Ok(id) => id,
        Err(error) => return internal_error(error),
    };
    let mut entities = vec![("region", page.region.id.as_str())];
    if let Some((kind, id)) = &page.listing_entity {
        entities.push((kind, id.as_str()));
    }
    entities.extend(
        page.products
            .iter()
            .chain(page.product.iter())
            .map(|product| ("product", product.product.handle.as_str())),
    );
    let mut headers = cache::page_headers(&tenant_id, &entities, template != "product");
    headers.insert(
        HeaderName::from_static("content-security-policy"),
        starter.csp.clone(),
    );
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
    let (settings, sections) =
        tokens::template_objects(theme.manifest(), &starter.settings, template);
    let store_name = branding.store_name.unwrap_or_default();
    let result = starter
        .environment
        .get_template(&format!("{template}.html.j2"))
        .and_then(|template| {
            template.render(context! {
                store => context! {
                    name => &store_name,
                    logo => branding.logo_url,
                    plan => entitlements.tier().as_str(),
                    locale => "en",
                    currency => &page.region.currency_code,
                },
                routes => context! {
                    home => format!("/{country}"),
                    listing => format!("/{country}/store"),
                    product => product_url,
                    page => page_url,
                },
                page => context! {
                    title => page.title.as_deref().unwrap_or(&store_name),
                    description => page.description,
                    canonical => path,
                },
                settings => Serde(settings),
                sections => Serde(sections),
                theme_styles => starter.style_block.clone(),
                product => Serde(page.product),
                collection => context! { products => Serde(page.products), pagination => Serde(page.pagination) },
            })
        });
    match result {
        Ok(html) => (headers, Html(html)).into_response(),
        Err(error) => internal_error(error),
    }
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

fn loader_response(error: LoaderError) -> Response {
    match error {
        LoaderError::NotFound { .. } => not_found(),
        LoaderError::Engine(error) => internal_error(error),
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
