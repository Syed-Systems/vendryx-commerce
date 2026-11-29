use stheno_api_store::products::is_public;
use stheno_product::{ProductCategoryDTO, ProductCollectionDTO};

use super::{expand_catalog_products, resolve_region, LoaderContext, LoaderResult, RegionData};

/// The storefront catalog page size.
pub const PRODUCTS_PER_PAGE: usize = 24;

/// A page of public catalog products with its region and pagination metadata.
#[derive(Debug, serde::Serialize)]
pub struct ProductListing {
    pub region: RegionData,
    pub products: Vec<stheno_api_store::product_expand::StoreProduct>,
    pub page: usize,
    pub page_size: usize,
    pub total: i64,
}

/// A category and its public products.
#[derive(Debug, serde::Serialize)]
pub struct CategoryListing {
    pub category: ProductCategoryDTO,
    pub listing: ProductListing,
}

/// A collection and its public products.
#[derive(Debug, serde::Serialize)]
pub struct CollectionListing {
    pub collection: ProductCollectionDTO,
    pub listing: ProductListing,
}

/// Loads one page of all published storefront products.
pub async fn load_listing(
    context: &LoaderContext,
    country_code: &str,
    page: usize,
) -> LoaderResult<ProductListing> {
    let region = resolve_region(context, country_code).await?;
    load_filtered_listing(context, region, page, None, None).await
}

/// Loads published products assigned to the public category identified by its handle.
pub async fn load_category_listing(
    context: &LoaderContext,
    country_code: &str,
    handle: &str,
    page: usize,
) -> LoaderResult<CategoryListing> {
    let region = resolve_region(context, country_code).await?;
    let category = context
        .product_service
        .get_public_category_by_handle(handle)
        .await?;
    let listing =
        load_filtered_listing(context, region, page, Some(category.id.to_string()), None).await?;

    Ok(CategoryListing { category, listing })
}

/// Loads published products assigned to the collection identified by its handle.
pub async fn load_collection_listing(
    context: &LoaderContext,
    country_code: &str,
    handle: &str,
    page: usize,
) -> LoaderResult<CollectionListing> {
    let region = resolve_region(context, country_code).await?;
    let collection = context
        .product_service
        .get_collection_by_handle(handle)
        .await?;
    let listing =
        load_filtered_listing(context, region, page, None, Some(collection.id.clone())).await?;

    Ok(CollectionListing {
        collection,
        listing,
    })
}

async fn load_filtered_listing(
    context: &LoaderContext,
    region: RegionData,
    requested_page: usize,
    category_id: Option<String>,
    collection_id: Option<String>,
) -> LoaderResult<ProductListing> {
    let page = requested_page.max(1);
    let offset = page
        .checked_sub(1)
        .and_then(|zero_based| zero_based.checked_mul(PRODUCTS_PER_PAGE));

    // ProductService rejects offsets outside Postgres' range. A very large page is
    // still a valid empty page, so fetch its authoritative public total at offset zero.
    let (products, total) = match offset.filter(|value| i64::try_from(*value).is_ok()) {
        Some(offset) => {
            context
                .product_service
                .query_published_products_paged(
                    category_id.as_deref(),
                    collection_id.as_deref(),
                    PRODUCTS_PER_PAGE,
                    offset,
                )
                .await?
        }
        None => {
            let (_, total) = context
                .product_service
                .query_published_products_paged(
                    category_id.as_deref(),
                    collection_id.as_deref(),
                    1,
                    0,
                )
                .await?;
            (Vec::new(), total)
        }
    };

    let products = products.into_iter().filter(is_public).collect::<Vec<_>>();
    let products = expand_catalog_products(context, &region, products).await?;

    Ok(ProductListing {
        region,
        products,
        page,
        page_size: PRODUCTS_PER_PAGE,
        total,
    })
}
