//! Durable, coalesced hostname invalidations for storefront-wide changes.

use stheno_db::diesel::{
    self, sql_query,
    sql_types::{BigInt, Nullable, Text},
    OptionalExtension, QueryableByName,
};
use stheno_db::diesel_async::{AsyncPgConnection, RunQueryDsl};
use stheno_db::{tenant, DbPool, Error};

/// Enqueues a hostname purge in the transaction that changes storefront appearance.
pub async fn enqueue(conn: &mut AsyncPgConnection) -> Result<(), Error> {
    sql_query(
        "INSERT INTO store.theme_purge DEFAULT VALUES
         ON CONFLICT (tenant_id) DO UPDATE
         SET generation = store.theme_purge.generation + 1,
             available_at = now(), after_hostname = NULL, last_error = NULL",
    )
    .execute(conn)
    .await
    .map_err(|error| Error::Database(error.to_string()))?;
    Ok(())
}

/// Identifies a leased generation so an old worker cannot acknowledge a newer change.
#[derive(QueryableByName)]
pub struct PurgeClaim {
    #[diesel(sql_type = Text)]
    pub tenant_id: String,
    #[diesel(sql_type = BigInt)]
    generation: i64,
    #[diesel(sql_type = Nullable<Text>)]
    pub after_hostname: Option<String>,
    #[diesel(sql_type = Text)]
    lease_token: String,
}

/// Claims the next due tenant on behalf of the platform scheduler.
pub async fn claim(pool: &DbPool) -> Result<Option<PurgeClaim>, Error> {
    tenant::scope(
        tenant::PLATFORM_SCOPE.to_owned(),
        tenant::with_tenant_conn(pool, |conn| {
            Box::pin(async move {
                sql_query(
                    "UPDATE store.theme_purge
                    SET lease_until = now() + interval '2 minutes', lease_token = $1
                    WHERE tenant_id = (
                        SELECT tenant_id FROM store.theme_purge
                        WHERE available_at <= now() AND (lease_until IS NULL OR lease_until <= now())
                        ORDER BY available_at, tenant_id
                        FOR UPDATE SKIP LOCKED LIMIT 1
                    )
                    RETURNING tenant_id, generation, lease_token, after_hostname",
                )
                .bind::<Text, _>(ulid::Ulid::new().to_string())
                .get_result(conn)
                .await
                .optional()
                .map_err(|error| Error::Database(error.to_string()))
            })
        }),
    )
    .await
}

impl PurgeClaim {
    /// Removes a delivered generation under its own tenant scope.
    pub async fn complete(self, pool: &DbPool) -> Result<(), Error> {
        tenant::scope(
            self.tenant_id.clone(),
            tenant::with_tenant_conn(pool, move |conn| {
                Box::pin(async move {
                    sql_query(
                        "DELETE FROM store.theme_purge
                        WHERE tenant_id = $1 AND generation = $2 AND lease_token = $3",
                    )
                    .bind::<Text, _>(self.tenant_id)
                    .bind::<BigInt, _>(self.generation)
                    .bind::<Text, _>(self.lease_token)
                    .execute(conn)
                    .await
                    .map_err(|error| Error::Database(error.to_string()))?;
                    Ok(())
                })
            }),
        )
        .await
    }

    /// Records a delivered batch and makes the next page eligible for the next tick.
    pub async fn advance(self, pool: &DbPool, last_hostname: String) -> Result<(), Error> {
        tenant::scope(
            self.tenant_id.clone(),
            tenant::with_tenant_conn(pool, move |conn| {
                Box::pin(async move {
                    sql_query(
                        "UPDATE store.theme_purge
                        SET after_hostname = $4, available_at = now(), last_error = NULL,
                            lease_until = NULL, lease_token = NULL
                        WHERE tenant_id = $1 AND generation = $2 AND lease_token = $3",
                    )
                    .bind::<Text, _>(self.tenant_id)
                    .bind::<BigInt, _>(self.generation)
                    .bind::<Text, _>(self.lease_token)
                    .bind::<Text, _>(last_hostname)
                    .execute(conn)
                    .await
                    .map_err(|error| Error::Database(error.to_string()))?;
                    Ok(())
                })
            }),
        )
        .await
    }

    /// Leaves a failed delivery durable and delays the next attempt.
    pub async fn retry(self, pool: &DbPool, error: String) -> Result<(), Error> {
        tenant::scope(
            self.tenant_id.clone(),
            tenant::with_tenant_conn(pool, move |conn| {
                Box::pin(async move {
                    sql_query(
                        "UPDATE store.theme_purge
                        SET available_at = now() + interval '5 minutes', last_error = $4,
                            lease_until = NULL, lease_token = NULL
                        WHERE tenant_id = $1 AND generation = $2 AND lease_token = $3",
                    )
                    .bind::<Text, _>(self.tenant_id)
                    .bind::<BigInt, _>(self.generation)
                    .bind::<Text, _>(self.lease_token)
                    .bind::<Text, _>(error)
                    .execute(conn)
                    .await
                    .map_err(|error| Error::Database(error.to_string()))?;
                    Ok(())
                })
            }),
        )
        .await
    }
}
