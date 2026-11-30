CREATE TABLE store.theme_purge (
    tenant_id text PRIMARY KEY DEFAULT current_setting('app.tenant_id', true),
    generation bigint NOT NULL DEFAULT 1,
    available_at timestamptz NOT NULL DEFAULT now(),
    lease_until timestamptz,
    lease_token text,
    after_hostname text,
    last_error text
);

-- serves: the CDN worker's oldest due hostname purge
CREATE INDEX idx_theme_purge_due ON store.theme_purge (available_at, tenant_id);

ALTER TABLE store.theme_purge ENABLE ROW LEVEL SECURITY;
ALTER TABLE store.theme_purge FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON store.theme_purge
    USING (tenant_id = (SELECT current_setting('app.tenant_id', true)))
    WITH CHECK (tenant_id = (SELECT current_setting('app.tenant_id', true)));
CREATE POLICY theme_purge_worker_read ON store.theme_purge FOR SELECT
    USING ((SELECT current_setting('app.tenant_id', true)) = 'ten_platform_registry');
CREATE POLICY theme_purge_worker_claim ON store.theme_purge FOR UPDATE
    USING ((SELECT current_setting('app.tenant_id', true)) = 'ten_platform_registry')
    WITH CHECK ((SELECT current_setting('app.tenant_id', true)) = 'ten_platform_registry');
GRANT SELECT, INSERT, UPDATE, DELETE ON store.theme_purge TO stheno_app;
