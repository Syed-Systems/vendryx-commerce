CREATE TABLE store.store_page (
    id          text        PRIMARY KEY,
    tenant_id   text        NOT NULL DEFAULT current_setting('app.tenant_id', true),
    handle      text        NOT NULL CHECK (handle ~ '^[a-z0-9][a-z0-9-]{0,63}$'),
    title       text        NOT NULL CHECK (length(title) BETWEEN 1 AND 120),
    body        text        NOT NULL CHECK (length(body) <= 60000),
    published   boolean     NOT NULL DEFAULT false,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    deleted_at  timestamptz
);
-- serves: GET /store/pages/{handle}
CREATE UNIQUE INDEX idx_store_page_handle
    ON store.store_page (tenant_id, handle) WHERE deleted_at IS NULL;
ALTER TABLE store.store_page ENABLE ROW LEVEL SECURITY;
ALTER TABLE store.store_page FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON store.store_page
    USING (tenant_id = (SELECT current_setting('app.tenant_id', true)))
    WITH CHECK (tenant_id = (SELECT current_setting('app.tenant_id', true)));
GRANT SELECT, INSERT, UPDATE, DELETE ON store.store_page TO stheno_app;
