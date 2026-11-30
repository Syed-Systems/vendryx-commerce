//! Service layer for `stheno-store`, backed by Postgres (P12-12).

use chrono::Utc;
use stheno_db::diesel::result::Error as DieselError;
use stheno_db::diesel::sql_types::{Bool, Integer, Nullable, Text};
use stheno_db::diesel::{self, sql_query, QueryableByName};
use stheno_db::diesel_async::{AsyncPgConnection, RunQueryDsl};
use stheno_db::{
    tenant, Conn, CrudRepository, DbPool, FilterOp, FilterSpec, OrderDirection, PgCrudRepository,
};
use stheno_types::{Error, Id, Result};

use crate::dto::*;
use crate::models::{Store, StoreCurrency, StoreLocale, StorePage, TenantBranding};

const MAX_STORE_PAGE_BODY_CHARS: usize = 60_000;

fn is_valid_store_page_handle(handle: &str) -> bool {
    let bytes = handle.as_bytes();
    (1..=64).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

fn validate_store_page_handle(handle: &str) -> Result<()> {
    if !is_valid_store_page_handle(handle) {
        return Err(Error::Invalid {
            code: "invalid_store_page_handle",
            message: "handle must match ^[a-z0-9][a-z0-9-]{0,63}$".to_string(),
            field: Some("handle".to_string()),
        });
    }
    Ok(())
}

fn validate_store_page_title(title: &str) -> Result<()> {
    let char_len = title.chars().count();
    if title.trim().is_empty() || !(1..=120).contains(&char_len) {
        return Err(Error::Invalid {
            code: "invalid_store_page_title",
            message: "title must be between 1 and 120 characters".to_string(),
            field: Some("title".to_string()),
        });
    }
    Ok(())
}

fn invalid_richtext(reason: &str) -> Error {
    Error::Invalid {
        code: "invalid_richtext",
        message: format!("body contains unsafe richtext: {reason}"),
        field: Some("body".to_string()),
    }
}

fn is_safe_richtext_url(value: &str) -> bool {
    if value.is_empty()
        || value.contains('\\')
        || value.contains('"')
        || value.contains('\'')
        || value
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return false;
    }

    if value.starts_with('/') {
        return !value.starts_with("//");
    }

    let Some(authority_and_path) = value.strip_prefix("https://") else {
        return false;
    };
    let authority = authority_and_path
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.is_empty()
        || authority.starts_with(':')
        || authority.contains('@')
        || authority.contains('&')
    {
        return false;
    }

    if authority.starts_with('[') {
        let Some(close) = authority.find(']') else {
            return false;
        };
        if close == 1 {
            return false;
        }
        let remainder = &authority[close + 1..];
        return remainder.is_empty()
            || (remainder.starts_with(':') && remainder[1..].parse::<u16>().is_ok());
    }

    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => (host, Some(port)),
        Some(_) => return false,
        None => (authority, None),
    };
    !host.is_empty()
        && host != "."
        && host.strip_prefix('.').is_none()
        && host.strip_suffix('.').is_none()
        && !host.contains("..")
        && port.map(|port| port.parse::<u16>().is_ok()).unwrap_or(true)
}

fn anchor_href(tag: &str) -> Option<&str> {
    let attribute = tag.strip_prefix("a href=")?;
    let quote = attribute.as_bytes().first().copied()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let value = &attribute[1..];
    let end = value.find(char::from(quote))?;
    if !value[end + 1..].is_empty() {
        return None;
    }
    Some(&value[..end])
}

fn push_escaped_text(out: &mut String, text: &str) {
    for ch in text.chars() {
        if ch == '>' {
            out.push_str("&gt;");
        } else {
            out.push(ch);
        }
    }
}

/// Validates and normalizes store-page richtext against the storefront allowlist
/// (`<p>`, `<strong>`, `<em>`, `<a href="https://...|/...">` only).
pub fn sanitize_richtext(input: &str) -> Result<String> {
    if input.chars().count() > MAX_STORE_PAGE_BODY_CHARS {
        return Err(Error::Invalid {
            code: "invalid_store_page_body",
            message: format!("body must be at most {MAX_STORE_PAGE_BODY_CHARS} characters"),
            field: Some("body".to_string()),
        });
    }

    let mut offset = 0;
    let mut open_tags: Vec<&'static str> = Vec::new();
    let mut out = String::with_capacity(input.len());

    while offset < input.len() {
        let Some(relative_start) = input[offset..].find('<') else {
            push_escaped_text(&mut out, &input[offset..]);
            break;
        };
        push_escaped_text(&mut out, &input[offset..offset + relative_start]);
        offset += relative_start;

        let tail = &input[offset..];
        let Some(relative_end) = tail.find('>') else {
            return Err(invalid_richtext("tag is not closed"));
        };
        let tag = &tail[1..relative_end];

        if let Some(closing) = tag.strip_prefix('/') {
            if !matches!(closing, "p" | "strong" | "em" | "a") {
                return Err(invalid_richtext("tag is not allowed"));
            }
            match open_tags.pop() {
                Some(open) if open == closing => {
                    out.push_str("</");
                    out.push_str(closing);
                    out.push('>');
                }
                _ => return Err(invalid_richtext("closing tag does not match an open tag")),
            }
        } else if matches!(tag, "p" | "strong" | "em") {
            if tag == "p" && open_tags.contains(&"p") {
                return Err(invalid_richtext("paragraph tags cannot be nested"));
            }
            open_tags.push(match tag {
                "p" => "p",
                "strong" => "strong",
                _ => "em",
            });
            out.push('<');
            out.push_str(tag);
            out.push('>');
        } else if let Some(href) = anchor_href(tag) {
            if open_tags.contains(&"a") {
                return Err(invalid_richtext("anchor tags cannot be nested"));
            }
            let path = href.split(['?', '#']).next().unwrap_or_default();
            if !is_safe_richtext_url(href) || (href.starts_with('/') && path.contains('&')) {
                return Err(invalid_richtext("anchor href is not a safe URL"));
            }
            open_tags.push("a");
            out.push_str("<a href=\"");
            out.push_str(href);
            out.push_str("\">");
        } else {
            return Err(invalid_richtext("tag or attribute is not allowed"));
        }

        offset += relative_end + 1;
    }

    if !open_tags.is_empty() {
        return Err(invalid_richtext("tag is not closed"));
    }
    if out.chars().count() > MAX_STORE_PAGE_BODY_CHARS {
        return Err(Error::Invalid {
            code: "invalid_store_page_body",
            message: format!("body must be at most {MAX_STORE_PAGE_BODY_CHARS} characters"),
            field: Some("body".to_string()),
        });
    }

    Ok(out)
}

fn validate_storefront_appearance(input: &UpsertStorefrontAppearanceInput) -> Result<()> {
    fn check(value: &Option<String>, field: &'static str, allowed: &[&str]) -> Result<()> {
        if let Some(value) = value.as_deref() {
            if !allowed.contains(&value) {
                return Err(Error::Invalid {
                    code: "invalid_storefront_appearance",
                    message: format!("unsupported value for {field}"),
                    field: Some(field.to_string()),
                });
            }
        }
        Ok(())
    }

    check(
        &input.storefront_archetype,
        "storefront_archetype",
        &["baseline", "editorial", "dense_catalog"],
    )?;
    check(
        &input.product_card_style,
        "product_card_style",
        &["standard", "editorial", "dense"],
    )?;
    check(
        &input.product_image_aspect,
        "product_image_aspect",
        &["square", "portrait", "landscape"],
    )
}

const THEME_SETTING_LOCK_NAMESPACE: i32 = 0x535448;

#[derive(QueryableByName)]
struct TenantScopeRow {
    #[diesel(sql_type = Nullable<Text>)]
    tenant_id: Option<String>,
}

#[derive(QueryableByName)]
struct AdvisoryLockRow {
    #[diesel(sql_type = Bool)]
    acquired: bool,
}

#[derive(QueryableByName)]
struct ThemeSettingExistsRow {
    #[diesel(sql_type = Bool)]
    target_exists: bool,
}

async fn lock_theme_settings_for_tenant(conn: &mut AsyncPgConnection) -> Result<()> {
    let scope: TenantScopeRow =
        sql_query("SELECT NULLIF(current_setting('app.tenant_id', true), '') AS tenant_id")
            .get_result(conn)
            .await
            .map_err(|error| Error::Database(error.to_string()))?;

    let tenant_id = match scope.tenant_id {
        Some(tenant_id) => tenant_id,
        None => {
            return Err(Error::Invalid {
                code: "tenant_not_established",
                message: "theme settings require a tenant-scoped connection".to_string(),
                field: None,
            });
        }
    };

    let lock: AdvisoryLockRow =
        sql_query("SELECT pg_advisory_xact_lock($1, hashtext($2)) IS NULL AS acquired")
            .bind::<Integer, _>(THEME_SETTING_LOCK_NAMESPACE)
            .bind::<Text, _>(&tenant_id)
            .get_result(conn)
            .await
            .map_err(|error| Error::Database(error.to_string()))?;
    let _acquired = lock.acquired;
    Ok(())
}

async fn save_theme_setting_on(
    conn: &mut AsyncPgConnection,
    theme_id: &str,
    values: &serde_json::Value,
    actor: Option<&str>,
) -> Result<crate::dto::ThemeSettingDTO> {
    let query = format!(
        "INSERT INTO {} (theme_id, values, updated_by)
         VALUES ($1, $2, $3)
         ON CONFLICT (tenant_id, theme_id) DO UPDATE
         SET values = EXCLUDED.values,
             updated_by = EXCLUDED.updated_by,
             updated_at = now()
         RETURNING tenant_id, theme_id, theme_version, is_active, values, updated_by, updated_at",
        crate::models::ThemeSettingEntity::TABLE
    );
    let entity: crate::models::ThemeSettingEntity = sql_query(query)
        .bind::<Text, _>(theme_id)
        .bind::<stheno_db::diesel::sql_types::Jsonb, _>(values)
        .bind::<Nullable<Text>, _>(actor)
        .get_result(conn)
        .await
        .map_err(|error| Error::Database(error.to_string()))?;
    Ok(entity.into_dto())
}

async fn set_active_theme_on(
    conn: &mut AsyncPgConnection,
    theme_id: &str,
) -> Result<crate::dto::ThemeSettingDTO> {
    let table = crate::models::ThemeSettingEntity::TABLE;
    let target: ThemeSettingExistsRow = sql_query(format!(
        "SELECT EXISTS (SELECT 1 FROM {table} WHERE theme_id = $1) AS target_exists"
    ))
    .bind::<Text, _>(theme_id)
    .get_result(&mut *conn)
    .await
    .map_err(|error| Error::Database(error.to_string()))?;
    if !target.target_exists {
        return Err(Error::NotFound {
            entity: "theme setting",
            id: theme_id.to_string(),
        });
    }

    sql_query(format!(
        "UPDATE {table}
         SET is_active = false, updated_at = now()
         WHERE is_active AND theme_id <> $1"
    ))
    .bind::<Text, _>(theme_id)
    .execute(&mut *conn)
    .await
    .map_err(|error| Error::Database(error.to_string()))?;

    let entity: crate::models::ThemeSettingEntity = sql_query(format!(
        "UPDATE {table}
         SET is_active = true, updated_at = now()
         WHERE theme_id = $1
         RETURNING tenant_id, theme_id, theme_version, is_active, values, updated_by, updated_at"
    ))
    .bind::<Text, _>(theme_id)
    .get_result(&mut *conn)
    .await
    .map_err(|error| match error {
        DieselError::NotFound => Error::NotFound {
            entity: "theme setting",
            id: theme_id.to_string(),
        },
        error => Error::Database(error.to_string()),
    })?;
    Ok(entity.into_dto())
}

#[derive(Clone)]
pub struct StoreService {
    pool: DbPool,
    stores: PgCrudRepository<Store>,
    currencies: PgCrudRepository<StoreCurrency>,
    locales: PgCrudRepository<StoreLocale>,
    branding: PgCrudRepository<TenantBranding>,
    pages: PgCrudRepository<StorePage>,
}

impl StoreService {
    pub fn new(pool: DbPool) -> Self {
        Self {
            pool: pool.clone(),
            stores: PgCrudRepository::new(pool.clone()),
            currencies: PgCrudRepository::new(pool.clone()),
            locales: PgCrudRepository::new(pool.clone()),
            branding: PgCrudRepository::new(pool.clone()),
            pages: PgCrudRepository::new(pool),
        }
    }

    pub async fn create_store(&self, input: CreateStoreInput) -> Result<StoreDTO> {
        let store_id: Id<Store> = Id::new();
        let store_id_str = store_id.to_string();
        let now = Utc::now();

        let store = Store {
            id: store_id,
            name: input.name,
            default_sales_channel_id: input.default_sales_channel_id,
            default_region_id: input.default_region_id,
            default_location_id: input.default_location_id,
            created_at: now,
            updated_at: now,
            deleted_at: None,
        };

        let created = self.stores.create(None, store).await?;

        let mut store_currencies = Vec::new();
        let default_curr = input
            .default_currency_code
            .clone()
            .unwrap_or_else(|| "usd".to_string());
        if let Some(currs) = input.supported_currencies {
            for c in currs {
                let is_default = c.to_lowercase() == default_curr.to_lowercase();
                store_currencies.push(StoreCurrency {
                    id: Id::new(),
                    store_id: store_id_str.clone(),
                    currency_code: c.to_lowercase(),
                    is_default,
                    created_at: now,
                    updated_at: now,
                    deleted_at: None,
                });
            }
        } else {
            store_currencies.push(StoreCurrency {
                id: Id::new(),
                store_id: store_id_str.clone(),
                currency_code: default_curr.to_lowercase(),
                is_default: true,
                created_at: now,
                updated_at: now,
                deleted_at: None,
            });
        }

        let mut store_locales = Vec::new();
        let default_loc = input
            .default_locale
            .clone()
            .unwrap_or_else(|| "en".to_string());
        if let Some(locs) = input.supported_locales {
            for l in locs {
                let is_default = l.to_lowercase() == default_loc.to_lowercase();
                store_locales.push(StoreLocale {
                    id: Id::new(),
                    store_id: store_id_str.clone(),
                    locale: l.to_lowercase(),
                    is_default,
                    created_at: now,
                    updated_at: now,
                    deleted_at: None,
                });
            }
        } else {
            store_locales.push(StoreLocale {
                id: Id::new(),
                store_id: store_id_str.clone(),
                locale: default_loc.to_lowercase(),
                is_default: true,
                created_at: now,
                updated_at: now,
                deleted_at: None,
            });
        }

        if !store_currencies.is_empty() {
            self.currencies
                .create_many(None, store_currencies.clone())
                .await?;
        }

        if !store_locales.is_empty() {
            self.locales
                .create_many(None, store_locales.clone())
                .await?;
        }

        Ok(StoreDTO {
            id: Id::from_string(created.id.to_string()).unwrap_or_default(),
            name: created.name,
            default_sales_channel_id: created.default_sales_channel_id,
            default_region_id: created.default_region_id,
            default_location_id: created.default_location_id,
            supported_currencies: store_currencies
                .iter()
                .map(|c| c.currency_code.clone())
                .collect(),
            default_currency_code: store_currencies
                .iter()
                .find(|c| c.is_default)
                .map(|c| c.currency_code.clone()),
            supported_locales: store_locales.iter().map(|l| l.locale.clone()).collect(),
            default_locale: store_locales
                .iter()
                .find(|l| l.is_default)
                .map(|l| l.locale.clone()),
            created_at: created.created_at,
            updated_at: created.updated_at,
        })
    }

    pub async fn get_store(&self, id: &str) -> Result<StoreDTO> {
        let store = self.stores.retrieve(None, id).await?;
        let store_id_str = store.id.to_string();

        let curr_filter = FilterSpec::new()
            .with_predicate("store_id", FilterOp::Eq(store_id_str.clone()))
            .with_predicate("deleted_at", FilterOp::IsNull)
            .with_pagination(0, 100);
        let store_currencies = self.currencies.list(None, &curr_filter).await?;

        let loc_filter = FilterSpec::new()
            .with_predicate("store_id", FilterOp::Eq(store_id_str))
            .with_predicate("deleted_at", FilterOp::IsNull)
            .with_pagination(0, 100);
        let store_locales = self.locales.list(None, &loc_filter).await?;

        Ok(StoreDTO {
            id: Id::from_string(store.id.to_string()).unwrap_or_default(),
            name: store.name,
            default_sales_channel_id: store.default_sales_channel_id,
            default_region_id: store.default_region_id,
            default_location_id: store.default_location_id,
            supported_currencies: store_currencies
                .iter()
                .map(|c| c.currency_code.clone())
                .collect(),
            default_currency_code: store_currencies
                .iter()
                .find(|c| c.is_default)
                .map(|c| c.currency_code.clone()),
            supported_locales: store_locales.iter().map(|l| l.locale.clone()).collect(),
            default_locale: store_locales
                .iter()
                .find(|l| l.is_default)
                .map(|l| l.locale.clone()),
            created_at: store.created_at,
            updated_at: store.updated_at,
        })
    }

    pub async fn get_default_store(&self) -> Result<StoreDTO> {
        let filter = FilterSpec::new()
            .with_predicate("deleted_at", FilterOp::IsNull)
            .with_order("created_at", OrderDirection::Asc)
            .with_pagination(0, 1);

        let stores = self.stores.list(None, &filter).await?;
        let store = stores.into_iter().next().ok_or_else(|| Error::NotFound {
            entity: "store",
            id: "default".to_string(),
        })?;

        self.get_store(&store.id.to_string()).await
    }

    pub async fn update_store(&self, id: &str, input: UpdateStoreInput) -> Result<StoreDTO> {
        let mut store = self.stores.retrieve(None, id).await?;

        if let Some(name) = input.name {
            store.name = name;
        }
        if input.default_sales_channel_id.is_some() {
            store.default_sales_channel_id = input.default_sales_channel_id;
        }
        if input.default_region_id.is_some() {
            store.default_region_id = input.default_region_id;
        }
        if input.default_location_id.is_some() {
            store.default_location_id = input.default_location_id;
        }
        store.updated_at = Utc::now();

        let store_id_str = store.id.to_string();
        self.stores.update(None, &store_id_str, store).await?;

        if let Some(currs) = input.supported_currencies {
            // Delete existing
            let curr_filter = FilterSpec::new()
                .with_predicate("store_id", FilterOp::Eq(store_id_str.clone()))
                .with_predicate("deleted_at", FilterOp::IsNull)
                .with_pagination(0, 100);
            let existing_currs = self.currencies.list(None, &curr_filter).await?;
            for ec in existing_currs {
                self.currencies.delete(None, &ec.id.to_string()).await?;
            }

            let default_curr = input
                .default_currency_code
                .unwrap_or_else(|| "usd".to_string());
            let mut store_currencies = Vec::new();
            for c in currs {
                let is_default = c.to_lowercase() == default_curr.to_lowercase();
                store_currencies.push(StoreCurrency {
                    id: Id::new(),
                    store_id: store_id_str.clone(),
                    currency_code: c.to_lowercase(),
                    is_default,
                    created_at: Utc::now(),
                    updated_at: Utc::now(),
                    deleted_at: None,
                });
            }
            if !store_currencies.is_empty() {
                self.currencies.create_many(None, store_currencies).await?;
            }
        }

        if let Some(locs) = input.supported_locales {
            // Delete existing
            let loc_filter = FilterSpec::new()
                .with_predicate("store_id", FilterOp::Eq(store_id_str.clone()))
                .with_predicate("deleted_at", FilterOp::IsNull)
                .with_pagination(0, 100);
            let existing_locs = self.locales.list(None, &loc_filter).await?;
            for el in existing_locs {
                self.locales.delete(None, &el.id.to_string()).await?;
            }

            let default_loc = input.default_locale.unwrap_or_else(|| "en".to_string());
            let mut store_locales = Vec::new();
            for l in locs {
                let is_default = l.to_lowercase() == default_loc.to_lowercase();
                store_locales.push(StoreLocale {
                    id: Id::new(),
                    store_id: store_id_str.clone(),
                    locale: l.to_lowercase(),
                    is_default,
                    created_at: Utc::now(),
                    updated_at: Utc::now(),
                    deleted_at: None,
                });
            }
            if !store_locales.is_empty() {
                self.locales.create_many(None, store_locales).await?;
            }
        }

        self.get_store(&store_id_str).await
    }

    pub async fn delete_store(&self, id: &str) -> Result<()> {
        let store = self.stores.retrieve(None, id).await?;
        self.stores.soft_delete(None, &store.id.to_string()).await
    }

    // ── Branding (P26-02, P26-03) ──────────────────────────────────────────

    /// Read the current tenant's active theme using the caller's transaction connection.
    pub async fn get_active_theme_setting(
        &self,
        conn: &mut Conn<'_>,
    ) -> Result<Option<ThemeSettingDTO>> {
        let query = format!(
            "SELECT tenant_id, theme_id, theme_version, is_active, values, updated_by, updated_at
             FROM {} WHERE is_active LIMIT 1",
            crate::models::ThemeSettingEntity::TABLE
        );
        let result: std::result::Result<crate::models::ThemeSettingEntity, DieselError> =
            sql_query(query).get_result(&mut **conn).await;
        match result {
            Ok(entity) => Ok(Some(entity.into_dto())),
            Err(DieselError::NotFound) => Ok(None),
            Err(error) => Err(Error::Database(error.to_string())),
        }
    }

    /// Save token values for a tenant/theme pair without changing the active theme.
    pub async fn save_theme_setting(
        &self,
        conn: &mut Conn<'_>,
        theme_id: &str,
        values: serde_json::Value,
        actor: Option<&str>,
    ) -> Result<ThemeSettingDTO> {
        save_theme_setting_on(conn, theme_id, &values, actor).await
    }

    /// Activate a previously saved theme on the caller's transaction connection.
    pub async fn set_active_theme(
        &self,
        conn: &mut Conn<'_>,
        theme_id: &str,
    ) -> Result<ThemeSettingDTO> {
        lock_theme_settings_for_tenant(conn).await?;
        set_active_theme_on(conn, theme_id).await
    }

    /// Save and activate one theme under a transaction-level, per-tenant lock.
    ///
    /// The caller must run this method inside the tenant transaction that also writes
    /// related records such as the hostname purge outbox row.
    pub async fn save_active_theme_setting_on(
        &self,
        conn: &mut AsyncPgConnection,
        theme_id: &str,
        values: &serde_json::Value,
        actor: &str,
    ) -> Result<ThemeSettingDTO> {
        lock_theme_settings_for_tenant(conn).await?;
        save_theme_setting_on(conn, theme_id, values, Some(actor)).await?;
        set_active_theme_on(conn, theme_id).await
    }

    /// Read the active theme using a tenant-scoped transaction from the service pool.
    pub async fn read_active_theme_setting(&self) -> Result<Option<ThemeSettingDTO>> {
        let service = self.clone();
        tenant::with_tenant_conn(&self.pool, move |conn| {
            Box::pin(async move {
                let mut conn = conn;
                service.get_active_theme_setting(&mut conn).await
            })
        })
        .await
    }

    /// Return the resolved branding for the current tenant.
    ///
    /// An absent row is not an error: we return `BrandingDTO::default()` so the
    /// storefront can substitute platform defaults without special-casing the caller.
    /// File IDs are not resolved to URLs here — the API layer queries the file
    /// module and injects `logo_url` / `favicon_url` before serialising.
    pub async fn get_branding(&self) -> Result<BrandingDTO> {
        let rows = self
            .branding
            .list(
                None,
                &FilterSpec::new()
                    .with_predicate("deleted_at", FilterOp::IsNull)
                    .with_pagination(0, 1),
            )
            .await?;

        match rows.into_iter().next() {
            None => Ok(BrandingDTO::default()),
            Some(b) => Ok(Self::to_branding_dto(&b, None, None)),
        }
    }

    /// Upsert the tenant's branding row (insert on first call, update thereafter).
    ///
    /// Idempotent: calling twice with the same input produces the same row.
    pub async fn upsert_branding(&self, input: UpsertBrandingInput) -> Result<BrandingDTO> {
        let rows = self
            .branding
            .list(
                None,
                &FilterSpec::new()
                    .with_predicate("deleted_at", FilterOp::IsNull)
                    .with_pagination(0, 1),
            )
            .await?;

        let now = Utc::now();
        let row = if let Some(mut existing) = rows.into_iter().next() {
            // Update existing row in place.
            if input.store_name.is_some() {
                existing.store_name = input.store_name;
            }
            if input.logo_file_id.is_some() {
                existing.logo_file_id = input.logo_file_id;
            }
            if input.favicon_file_id.is_some() {
                existing.favicon_file_id = input.favicon_file_id;
            }
            if input.font_key.is_some() {
                existing.font_key = input.font_key;
            }
            if input.color_primary.is_some() {
                existing.color_primary = input.color_primary;
            }
            if input.color_secondary.is_some() {
                existing.color_secondary = input.color_secondary;
            }
            if input.color_accent.is_some() {
                existing.color_accent = input.color_accent;
            }
            if input.color_background.is_some() {
                existing.color_background = input.color_background;
            }
            if input.color_surface.is_some() {
                existing.color_surface = input.color_surface;
            }
            if input.color_text.is_some() {
                existing.color_text = input.color_text;
            }
            existing.updated_at = now;
            self.branding
                .update(None, &existing.id.to_string(), existing)
                .await?
        } else {
            // Create on first upsert.
            let new_row = TenantBranding {
                id: Id::new(),
                store_name: input.store_name,
                logo_file_id: input.logo_file_id,
                favicon_file_id: input.favicon_file_id,
                font_key: input.font_key,
                color_primary: input.color_primary,
                color_secondary: input.color_secondary,
                color_accent: input.color_accent,
                color_background: input.color_background,
                color_surface: input.color_surface,
                color_text: input.color_text,
                storefront_archetype: None,
                product_card_style: None,
                product_image_aspect: None,
                created_at: now,
                updated_at: now,
                deleted_at: None,
            };
            self.branding.create(None, new_row).await?
        };

        Ok(Self::to_branding_dto(&row, None, None))
    }

    /// Return the tenant's persisted, reversible storefront composition choices.
    pub async fn get_storefront_appearance(&self) -> Result<StorefrontAppearanceDTO> {
        let rows = self
            .branding
            .list(
                None,
                &FilterSpec::new()
                    .with_predicate("deleted_at", FilterOp::IsNull)
                    .with_pagination(0, 1),
            )
            .await?;
        Ok(rows
            .into_iter()
            .next()
            .map_or_else(StorefrontAppearanceDTO::default, |row| {
                StorefrontAppearanceDTO {
                    storefront_archetype: row.storefront_archetype,
                    product_card_style: row.product_card_style,
                    product_image_aspect: row.product_image_aspect,
                }
            }))
    }

    /// Persist merchant-selected appearance values after strict allowlist validation.
    pub async fn upsert_storefront_appearance(
        &self,
        input: UpsertStorefrontAppearanceInput,
    ) -> Result<StorefrontAppearanceDTO> {
        validate_storefront_appearance(&input)?;

        let rows = self
            .branding
            .list(
                None,
                &FilterSpec::new()
                    .with_predicate("deleted_at", FilterOp::IsNull)
                    .with_pagination(0, 1),
            )
            .await?;
        let now = Utc::now();
        let row = if let Some(mut existing) = rows.into_iter().next() {
            if input.storefront_archetype.is_some() {
                existing.storefront_archetype = input.storefront_archetype;
            }
            if input.product_card_style.is_some() {
                existing.product_card_style = input.product_card_style;
            }
            if input.product_image_aspect.is_some() {
                existing.product_image_aspect = input.product_image_aspect;
            }
            existing.updated_at = now;
            self.branding
                .update(None, &existing.id.to_string(), existing)
                .await?
        } else {
            let row = TenantBranding {
                id: Id::new(),
                store_name: None,
                logo_file_id: None,
                favicon_file_id: None,
                font_key: None,
                color_primary: None,
                color_secondary: None,
                color_accent: None,
                color_background: None,
                color_surface: None,
                color_text: None,
                storefront_archetype: input.storefront_archetype,
                product_card_style: input.product_card_style,
                product_image_aspect: input.product_image_aspect,
                created_at: now,
                updated_at: now,
                deleted_at: None,
            };
            self.branding.create(None, row).await?
        };
        Ok(StorefrontAppearanceDTO {
            storefront_archetype: row.storefront_archetype,
            product_card_style: row.product_card_style,
            product_image_aspect: row.product_image_aspect,
        })
    }

    fn to_branding_dto(
        b: &TenantBranding,
        logo_url: Option<String>,
        favicon_url: Option<String>,
    ) -> BrandingDTO {
        BrandingDTO {
            id: Some(b.id.to_string()),
            store_name: b.store_name.clone(),
            logo_url: logo_url.or_else(|| b.logo_file_id.clone()),
            favicon_url: favicon_url.or_else(|| b.favicon_file_id.clone()),
            font_key: b.font_key.clone(),
            color_primary: b.color_primary.clone(),
            color_secondary: b.color_secondary.clone(),
            color_accent: b.color_accent.clone(),
            color_background: b.color_background.clone(),
            color_surface: b.color_surface.clone(),
            color_text: b.color_text.clone(),
            updated_at: Some(b.updated_at),
        }
    }

    // ── Store Pages (T4.10) ────────────────────────────────────────────────

    /// List all non-deleted store pages for the current tenant.
    pub async fn list_store_pages(&self) -> Result<Vec<StorePageDTO>> {
        let filter = FilterSpec::new()
            .with_predicate("deleted_at", FilterOp::IsNull)
            .with_order("handle", OrderDirection::Asc)
            .with_pagination(0, stheno_db::MAX_PAGE_LIMIT);
        let rows = self.pages.list(None, &filter).await?;
        Ok(rows.into_iter().map(Self::to_store_page_dto).collect())
    }

    /// Retrieve a non-deleted store page by id (for Admin).
    pub async fn get_store_page(&self, id: &str) -> Result<StorePageDTO> {
        let page = self.pages.retrieve(None, id).await?;
        Ok(Self::to_store_page_dto(page))
    }

    /// Retrieve a published, non-deleted store page by handle (for Storefront / Store API).
    ///
    /// Unpublished or missing pages return `Error::NotFound` so callers never leak drafts.
    pub async fn get_published_store_page_by_handle(&self, handle: &str) -> Result<StorePageDTO> {
        if !is_valid_store_page_handle(handle) {
            return Err(Error::NotFound {
                entity: "store_page",
                id: handle.to_string(),
            });
        }
        let filter = FilterSpec::new()
            .with_predicate("handle", FilterOp::Eq(handle.to_string()))
            .with_predicate("deleted_at", FilterOp::IsNull)
            .with_pagination(0, 1);
        let mut rows = self.pages.list(None, &filter).await?;
        let Some(mut page) = rows.pop().filter(|p| p.published) else {
            return Err(Error::NotFound {
                entity: "store_page",
                id: handle.to_string(),
            });
        };
        page.body = sanitize_richtext(&page.body)?;
        Ok(Self::to_store_page_dto(page))
    }

    /// Create a store page in its own transaction.
    pub async fn create_store_page(&self, input: CreateStorePageInput) -> Result<StorePageDTO> {
        self.create_store_page_inner(None, input).await
    }

    /// Create a store page using the caller's tenant-scoped transaction connection.
    pub async fn create_store_page_on(
        &self,
        conn: &mut AsyncPgConnection,
        input: CreateStorePageInput,
    ) -> Result<StorePageDTO> {
        self.create_store_page_inner(Some(conn), input).await
    }

    /// Update a store page in its own transaction.
    pub async fn update_store_page(
        &self,
        id: &str,
        input: UpdateStorePageInput,
    ) -> Result<StorePageDTO> {
        self.update_store_page_inner(None, id, input).await
    }

    /// Update a store page using the caller's tenant-scoped transaction connection.
    pub async fn update_store_page_on(
        &self,
        conn: &mut AsyncPgConnection,
        id: &str,
        input: UpdateStorePageInput,
    ) -> Result<StorePageDTO> {
        self.update_store_page_inner(Some(conn), id, input).await
    }

    /// Soft-delete a store page in its own transaction.
    pub async fn delete_store_page(&self, id: &str) -> Result<()> {
        self.delete_store_page_inner(None, id).await
    }

    /// Soft-delete a store page using the caller's tenant-scoped transaction connection.
    pub async fn delete_store_page_on(&self, conn: &mut AsyncPgConnection, id: &str) -> Result<()> {
        self.delete_store_page_inner(Some(conn), id).await
    }

    async fn create_store_page_inner(
        &self,
        conn: Option<&mut AsyncPgConnection>,
        input: CreateStorePageInput,
    ) -> Result<StorePageDTO> {
        validate_store_page_handle(&input.handle)?;
        validate_store_page_title(&input.title)?;
        let body = sanitize_richtext(&input.body)?;
        let now = Utc::now();
        let page = StorePage {
            id: Id::new(),
            handle: input.handle,
            title: input.title,
            body,
            published: input.published.unwrap_or(false),
            created_at: now,
            updated_at: now,
            deleted_at: None,
        };
        let created = match conn {
            Some(c) => {
                let mut c_ref: Conn<'_> = c;
                self.pages.create(Some(&mut c_ref), page).await?
            }
            None => self.pages.create(None, page).await?,
        };
        Ok(Self::to_store_page_dto(created))
    }

    async fn update_store_page_inner(
        &self,
        mut conn: Option<&mut AsyncPgConnection>,
        id: &str,
        input: UpdateStorePageInput,
    ) -> Result<StorePageDTO> {
        let mut existing = match conn.as_deref_mut() {
            Some(c) => {
                let mut c_ref: Conn<'_> = c;
                self.pages.retrieve(Some(&mut c_ref), id).await?
            }
            None => self.pages.retrieve(None, id).await?,
        };

        if let Some(handle) = input.handle {
            validate_store_page_handle(&handle)?;
            if handle != existing.handle {
                let conflict_filter = FilterSpec::new()
                    .with_predicate("handle", FilterOp::Eq(handle.clone()))
                    .with_predicate("deleted_at", FilterOp::IsNull)
                    .with_pagination(0, 1);
                let conflicts = match conn.as_deref_mut() {
                    Some(c) => {
                        let mut c_ref: Conn<'_> = c;
                        self.pages.list(Some(&mut c_ref), &conflict_filter).await?
                    }
                    None => self.pages.list(None, &conflict_filter).await?,
                };
                if conflicts.iter().any(|p| p.id != existing.id) {
                    return Err(Error::Conflict {
                        code: "entity_already_exists",
                        message: format!("store_page with handle '{handle}' already exists"),
                    });
                }
            }
            existing.handle = handle;
        }
        if let Some(title) = input.title {
            validate_store_page_title(&title)?;
            existing.title = title;
        }
        if let Some(body) = input.body {
            existing.body = sanitize_richtext(&body)?;
        }
        if let Some(published) = input.published {
            existing.published = published;
        }
        existing.updated_at = Utc::now();

        let page_id = existing.id.to_string();
        let updated = match conn {
            Some(c) => {
                let mut c_ref: Conn<'_> = c;
                self.pages
                    .update(Some(&mut c_ref), &page_id, existing)
                    .await?
            }
            None => self.pages.update(None, &page_id, existing).await?,
        };
        Ok(Self::to_store_page_dto(updated))
    }

    async fn delete_store_page_inner(
        &self,
        mut conn: Option<&mut AsyncPgConnection>,
        id: &str,
    ) -> Result<()> {
        let existing = match conn.as_deref_mut() {
            Some(c) => {
                let mut c_ref: Conn<'_> = c;
                self.pages.retrieve(Some(&mut c_ref), id).await?
            }
            None => self.pages.retrieve(None, id).await?,
        };
        let page_id = existing.id.to_string();
        match conn {
            Some(c) => {
                let mut c_ref: Conn<'_> = c;
                self.pages.soft_delete(Some(&mut c_ref), &page_id).await
            }
            None => self.pages.soft_delete(None, &page_id).await,
        }
    }

    fn to_store_page_dto(page: StorePage) -> StorePageDTO {
        StorePageDTO {
            id: Id::from_ulid(page.id.ulid()),
            handle: page.handle,
            title: page.title,
            body: page.body,
            published: page.published,
            created_at: page.created_at,
            updated_at: page.updated_at,
        }
    }
}

#[cfg(test)]
mod storefront_appearance_tests {
    use super::validate_storefront_appearance;
    use crate::dto::UpsertStorefrontAppearanceInput;

    #[test]
    fn allows_supported_storefront_appearance_values() {
        assert!(
            validate_storefront_appearance(&UpsertStorefrontAppearanceInput {
                storefront_archetype: Some("editorial".into()),
                product_card_style: Some("dense".into()),
                product_image_aspect: Some("square".into()),
            })
            .is_ok()
        );
    }

    #[test]
    fn rejects_unsupported_appearance_values_before_persistence() {
        let error = validate_storefront_appearance(&UpsertStorefrontAppearanceInput {
            storefront_archetype: Some("custom-css".into()),
            product_card_style: None,
            product_image_aspect: None,
        });
        assert!(matches!(error, Err(stheno_types::Error::Invalid { .. })));
    }
}
