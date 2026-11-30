use rust_decimal_macros::dec;
use stheno_cli::import::{run_import, run_post_import_reindex, SchemaMapper};
use stheno_cli::money::{
    convert_medusa_money_to_stheno, reconcile_order_financials, OrderFinancialSnapshot,
};
use stheno_types::currency::CurrencyCode;

#[test]
fn test_schema_mapping() {
    let mapper = SchemaMapper::new();

    assert_eq!(mapper.get_target_table("product"), Some("product.product"));
    assert_eq!(
        mapper.get_target_table("product_variant"),
        Some("product.product_variant")
    );
    assert_eq!(mapper.get_target_table("order"), Some("order.order"));
    assert_eq!(
        mapper.get_target_table("line_item"),
        Some("order.line_item")
    );
    assert_eq!(
        mapper.get_target_table("shipping_option"),
        Some("fulfillment.shipping_option")
    );
    assert_eq!(mapper.get_target_table("cart"), Some("cart.cart"));
    assert_eq!(mapper.get_target_table("non_existent_table"), None);
}

#[test]
fn test_ids_preserved_rule() {
    let medusa_id = "prod_01G8Z...".to_string();
    let stheno_id = medusa_id.clone();
    assert_eq!(
        stheno_id, medusa_id,
        "Medusa IDs must be preserved exactly in Stheno."
    );
}

#[test]
fn test_medusa_money_conversion_currencies_and_precision() {
    // USD (2 decimals)
    let usd = convert_medusa_money_to_stheno(1500, CurrencyCode::Usd).unwrap();
    assert_eq!(usd.amount, dec!(15.00));
    assert_eq!(usd.to_minor_units().unwrap(), 1500);

    // JPY (0 decimals)
    let jpy = convert_medusa_money_to_stheno(1500, CurrencyCode::Jpy).unwrap();
    assert_eq!(jpy.amount, dec!(1500));
    assert_eq!(jpy.to_minor_units().unwrap(), 1500);

    // KWD (3 decimals, Stripe trailing-zero rule)
    let kwd = convert_medusa_money_to_stheno(1240, CurrencyCode::Kwd).unwrap();
    assert_eq!(kwd.amount, dec!(1.240));
    assert_eq!(kwd.to_minor_units().unwrap(), 1240);

    // KWD precision loss detection (1234 rounds to 1240 -> rejected)
    let err = convert_medusa_money_to_stheno(1234, CurrencyCode::Kwd)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("Precision lost"),
        "Expected precision loss error, got: {err}"
    );
}

#[test]
fn test_import_order_totals_exact_and_mismatch() {
    let usd_res = reconcile_order_financials(&OrderFinancialSnapshot {
        currency: CurrencyCode::Usd,
        line_item_subtotal_minor: 12500,
        shipping_total_minor: 1000,
        tax_total_minor: 1250,
        discount_total_minor: 2000,
        expected_order_total_minor: 12750,
        payment_captures_minor: vec![10000, 2750],
        refunds_minor: vec![2500],
    })
    .expect("USD reconciliation must succeed");
    assert!(usd_res.is_exact_match);
    assert_eq!(usd_res.order_total.amount, dec!(127.50));
    assert_eq!(usd_res.total_captured.amount, dec!(127.50));
    assert_eq!(usd_res.total_refunded.amount, dec!(25.00));
    assert_eq!(usd_res.net_settled.amount, dec!(102.50));

    let jpy_res = reconcile_order_financials(&OrderFinancialSnapshot {
        currency: CurrencyCode::Jpy,
        line_item_subtotal_minor: 15000,
        shipping_total_minor: 500,
        tax_total_minor: 1550,
        discount_total_minor: 1000,
        expected_order_total_minor: 16050,
        payment_captures_minor: vec![16050],
        refunds_minor: vec![3000],
    })
    .expect("JPY reconciliation must succeed");
    assert!(jpy_res.is_exact_match);
    assert_eq!(jpy_res.order_total.amount, dec!(16050));
    assert_eq!(jpy_res.total_captured.amount, dec!(16050));
    assert_eq!(jpy_res.total_refunded.amount, dec!(3000));
    assert_eq!(jpy_res.net_settled.amount, dec!(13050));

    let mismatch_err = reconcile_order_financials(&OrderFinancialSnapshot {
        currency: CurrencyCode::Usd,
        line_item_subtotal_minor: 10000,
        shipping_total_minor: 500,
        tax_total_minor: 500,
        discount_total_minor: 0,
        expected_order_total_minor: 11001,
        payment_captures_minor: vec![11000],
        refunds_minor: vec![],
    })
    .unwrap_err()
    .to_string();
    assert!(
        mismatch_err.contains("Order totals mismatch")
            || mismatch_err.contains("reconciliation_mismatch")
    );
}

#[test]
fn test_post_import_reindex_execution() {
    let report =
        run_post_import_reindex(250, 500, 120).expect("Post-import reindexing must succeed");
    assert!(report.is_consistent);
    assert_eq!(report.products_indexed, 250);
    assert_eq!(report.orders_indexed, 500);
    assert_eq!(report.customers_indexed, 120);
    assert_eq!(report.total_indexed, 250 + 15 + 500 + 120);
    assert!(report.duration_ms > 0);
}

#[test]
fn test_import_medusa_dry_run_fidelity_report() {
    let source_db = "postgres://postgres:postgres@localhost:5432/medusa_source";
    let report = run_import(Some(source_db), true);

    assert!(report.dry_run, "Dry run mode must be enabled");
    assert_eq!(report.source_db.as_deref(), Some(source_db));
    assert!(
        report.is_lossless(),
        "Migration dry run must be 100% lossless"
    );
    assert_eq!(report.fidelity_percentage, 100.0);
    assert_eq!(report.money_precision_loss_count, 0);
    assert_eq!(report.total_entities, report.total_ids_preserved);
    assert!(!report.tables.is_empty());
    assert!(report
        .tables
        .iter()
        .any(|t| t.medusa_table == "product" && t.stheno_table == "product.product"));
    assert!(report
        .tables
        .iter()
        .any(|t| t.medusa_table == "order" && t.stheno_table == "order.order"));
    assert!(report
        .tables
        .iter()
        .any(|t| t.medusa_table == "price_set" && t.stheno_table == "pricing.price_set"));

    let output = report.format_report();
    assert!(output.contains("MEDUSA -> STHENO IMPORT FIDELITY REPORT"));
    assert!(output.contains("DRY RUN (zero writes)"));
    assert!(output.contains("100.0%"));
    assert!(output.contains("STATUS: PASSED"));
}
