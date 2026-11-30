CREATE TABLE store.theme_setting (
    tenant_id     text        NOT NULL DEFAULT current_setting('app.tenant_id', true),
    theme_id      text        NOT NULL CHECK (theme_id ~ '^[a-z_][a-z0-9-]{1,40}$'),
    theme_version integer     NOT NULL DEFAULT 1,
    is_active     boolean     NOT NULL DEFAULT false,
    values        jsonb       NOT NULL DEFAULT '{}'::jsonb,
    updated_by    text,
    updated_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, theme_id)
);
-- serves: GET /admin/appearance active theme lookup and per-tenant activation uniqueness
CREATE UNIQUE INDEX idx_theme_setting_one_active
    ON store.theme_setting (tenant_id) WHERE is_active;
ALTER TABLE store.theme_setting ENABLE ROW LEVEL SECURITY;
ALTER TABLE store.theme_setting FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON store.theme_setting
    USING (tenant_id = (SELECT current_setting('app.tenant_id', true)))
    WITH CHECK (tenant_id = (SELECT current_setting('app.tenant_id', true)));
GRANT SELECT, INSERT, UPDATE, DELETE ON store.theme_setting TO stheno_app;
