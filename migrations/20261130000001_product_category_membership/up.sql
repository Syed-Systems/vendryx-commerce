CREATE TABLE product.product_category_product (
    category_id TEXT NOT NULL REFERENCES product.product_category(id) ON DELETE CASCADE,
    product_id TEXT NOT NULL REFERENCES product.product(id) ON DELETE CASCADE,
    PRIMARY KEY (category_id, product_id)
);

ALTER TABLE product.product_category_product
    ADD COLUMN tenant_id TEXT NOT NULL DEFAULT current_setting('app.tenant_id', true);
ALTER TABLE product.product_category_product ENABLE ROW LEVEL SECURITY;
ALTER TABLE product.product_category_product FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON product.product_category_product
    USING (tenant_id = (SELECT current_setting('app.tenant_id', true)))
    WITH CHECK (tenant_id = (SELECT current_setting('app.tenant_id', true)));
GRANT SELECT, INSERT, DELETE ON product.product_category_product TO stheno_app;
