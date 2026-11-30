# Theme authoring contract

**Status:** contract v1. Accepted in [ADR-038](DECISIONS.md#adr-038).

This is the one page a theme author needs, whether the author is a person or a design tool.
A theme is **design only**. The engine supplies every piece of data and owns every piece of
commerce logic.

## 1. What you deliver

One folder, `themes/<theme-id>/`, and nothing outside it.

```
themes/<theme-id>/
  theme.json
  templates/
    layout.html.j2  index.html.j2  collection.html.j2  product.html.j2
    cart.html.j2    page.html.j2
    account/  login, dashboard, profile, addresses, orders, order-detail (.html.j2)
    order/    confirmed, transfer, transfer-accept, transfer-decline (.html.j2)
    partials/ anything you want to reuse: product-card, price, pagination, ...
  assets/
    theme.css
    islands/*.js
    images/*        small theme art only; never product photos
```

Templates use [minijinja](https://docs.rs/minijinja), which follows Jinja2 syntax:
`{{ value }}`, `{% for %}`, `{% if %}`, `{% include %}`, `{% macro %}`.

## 2. `theme.json`: every visual and copy choice is a token

```json
{
  "schema_version": 1,
  "id": "my-theme",
  "name": "My Theme",
  "tokens": [
    { "id": "canvas", "type": "color", "default": "#FAF8F5", "label": "Page background" },
    { "id": "ink", "type": "color", "default": "#1A1F1C", "label": "Text" },
    { "id": "accent", "type": "color", "default": "#2F6B4F", "label": "Accent" },
    { "id": "font_heading", "type": "font", "options": ["playfair", "cinzel"], "default": "playfair", "label": "Heading font" },
    { "id": "radius_card", "type": "range", "min": 0, "max": 32, "unit": "px", "default": 12, "label": "Card corners" },
    { "id": "card_style", "type": "select", "options": ["minimal", "framed"], "default": "minimal", "label": "Product card" },
    { "id": "grid_columns", "type": "range", "min": 2, "max": 5, "default": 4, "label": "Products per row" }
  ],
  "sections": {
    "index": [
      { "type": "hero", "settings": [
        { "id": "heading", "type": "text", "max_length": 80, "default": "Made to last", "label": "Heading" },
        { "id": "image", "type": "image", "label": "Image" },
        { "id": "cta_label", "type": "text", "max_length": 24, "default": "Shop now", "label": "Button" }
      ]}
    ]
  }
}
```

| Type | Use it for | Rules |
|---|---|---|
| `color` | every colour | `#RRGGBB` or `#RRGGBBAA`; `ink` and `canvas` are required with contrast `>= 4.5:1` |
| `range` | sizes, radii, spacing, counts | `min`, `max`, `default`, optional `unit` |
| `select` | layout and style choices | `options` list, `default` |
| `font` | typefaces | keys from `FONTS.md` only (`inter`, `geist`, `noto_sans_bengali`, `playfair`, `plus_jakarta_sans`, `roboto`, `cinzel`), never a URL |
| `text` | headings, labels, button text | `max_length` required, `default` within `max_length` |
| `richtext` | longer copy | `max_length` required; sanitized (paragraphs, bold, italic, links only) |
| `image` | hero and banner art | no `default` field; picked from the merchant's media |
| `url` | links | `default` is `null`, `https://...`, or a same-origin `/...` path |
| `boolean` | show or hide an element | boolean `default` |

The `label` (1–60 characters) is what the merchant sees in the admin Appearance screen. Token IDs
must match `^[a-z][a-z0-9_]{0,40}$`, and `theme.json` `id` must match the theme folder name.

## 3. Using tokens

- In `<head>`, load the stylesheet and compiled token block:
  `<link rel="stylesheet" href="{{ "theme.css" | asset_url }}">` and `<style>{{ theme_styles }}</style>`.
- The engine compiles CSS-backed tokens (`color`, `range`, `font`, `select`) onto `:root` as
  `--theme-<id>`. Range tokens with a `unit` already include the unit in `--theme-<id>` (use
  `border-radius: var(--theme-radius_card);`); unitless ranges can be multiplied with `calc(...)`
  (e.g. `calc(var(--theme-space_unit) * 2)`).
- In templates: `{{ settings.<token_id> }}` and `{{ sections.<section_type>.settings.<setting_id> }}`.
- **No literals:** no `#hex`, `rgb()`, `rgba()`, `hsl()`, `hsla()`, or CSS named colours (`white`,
  `black`, `gray`, etc.); `font-family`, `box-shadow`, and `border-radius` declarations must be a
  single `var(--...)` reference (or `0` for `box-shadow` and `border-radius`). The gate fails the
  theme otherwise.

## 4. Data you receive (read-only)

Read from `crates/storefront/stheno-storefront/src/router.rs` (`render_template`) and
`crates/storefront/stheno-storefront/src/loaders/`:

| Object | Exact fields |
|---|---|
| `store` | `name`, `logo`, `plan`, `locale`, `currency` |
| `routes` | `home`, `listing`, `product(handle)`, `page(n)` |
| `page` | `title`, `description`, `canonical` |
| `settings` | map of global `<token_id>` values from `theme.json` |
| `sections` | map of `<section_type>.settings.<setting_id>` for the current page template |
| `theme_styles` | safe `:root{...}` CSS string emitted by the token compiler |
| `product` | `product.html.j2` only (`null` elsewhere): `id`, `title`, `handle`, `subtitle`, `description`, `status`, `thumbnail`, `discountable`, `created_at`, `updated_at`, `images[]`, `options[]` (`id`, `title`, `product_id`, `values[]` `{id, value}`), `variants[]` (`id`, `product_id`, `title`, `sku`, `barcode`, `allow_backorder`, `manage_inventory`, `inventory_quantity`, `options[]` `{option_id, value}`, `calculated_price` `{id, calculated_amount, original_amount, currency_code, is_calculated_price_price_list, calculated_price: {price_list_type}}`) |
| `collection` | `index.html.j2` & `collection.html.j2`: `products[]` (list of `product` objects), `pagination` (`page`, `page_size`, `total`, `has_previous`, `has_next`; `null` on `product.html.j2`) |

Filters (`crates/storefront/stheno-storefront/src/filters.rs`), and nothing else exists:

| Filter | Example | Output |
|---|---|---|
| `money(currency_code)` | `{{ variant.calculated_price.calculated_amount \| money(variant.calculated_price.currency_code) }}` | `$20.00`, `৳14,400`, `€1,234.50` |
| `image_url(width)` | `{{ product.thumbnail \| image_url(640) }}` | URL snapped to `160`, `320`, `640`, `960`, or `1280` |
| `asset_url` | `{{ "theme.css" \| asset_url }}` | immutable hashed URL for a file in `assets/` |
| `t` | `{{ "cart.empty" \| t }}` | the store's locale string for that key |
| `date(format)` | `{{ product.created_at \| date("short") }}` | `27 Nov 2026` (`"long"`: `27 November 2026`) |

A variant with no price for the shopper's region has no `calculated_price`. Render "Unavailable"
for it, never `0`:

```jinja
{% if variant.calculated_price %}{{ variant.calculated_price.calculated_amount | money(variant.calculated_price.currency_code) }}{% else %}Unavailable{% endif %}
```

**Never write data into a theme.** No product names, prices, ratings, review text, stock counts,
"trusted by N" figures, delivery promises or statistics. If a design needs a number, it must
come from an object above. If no object supplies it, leave the element out.

## 5. Core partials you include and cannot replace

Include `{% include "core/attribution.html.j2" %}` in `layout.html.j2`'s footer (the Free-plan
"Powered by Vendryx" line). Style around core partials with tokens; never create a
`templates/core/` directory in a theme pack.

## 6. Interaction scripts (`assets/islands/*.js`)

For drawers, galleries, sliders, cart count, WebGL scenes. They may call only same-origin
`/store/*` endpoints, must never compute a price or total (display what the engine returns), never
use `innerHTML` with data, and load nothing from another origin. Pages must work, and be
readable, before the script runs.

## 7. Before you hand it over

```
bash scripts/check-theme-pack.sh
```

It checks everything in this document, including WCAG 2.2 AA contrast for your default colours.
A theme that fails is not merged.

## 8. Prompt for AI design tools

> Design a storefront theme for the Vendryx engine. Output one folder `themes/<theme-id>/`
> starting from `themes/_starter/` and following `docs/THEME_AUTHORING.md` exactly: minijinja
> templates matching `themes/_starter/templates/`, one `assets/theme.css`, optional interaction
> scripts in `assets/islands/`, and a `theme.json` (`schema_version: 1`, `id` matching the
> folder, `ink` and `canvas` colour tokens with WCAG contrast `>= 4.5:1`, curated font keys from
> `docs/FONTS.md`, and `max_length` on all `text`/`richtext` tokens). Reference tokens in CSS only
> via `var(--theme-<id>)` (or `0` for `box-shadow`/`border-radius`; zero `#hex`, `rgb()`, `hsl()`,
> or CSS named colours) and in templates via `settings` / `sections.<type>.settings`. Render data
> only from the section 4 objects (`store`, `routes`, `page`, `product`, `collection`) using
> `money`, `image_url`, and `asset_url`, with `"Unavailable"` when `calculated_price` is absent.
> Include `core/attribution.html.j2` in `layout.html.j2` and never create `templates/core/`. Do not
> use `|safe`, `innerHTML`, external URLs, or any invented product names, prices, ratings,
> statistics, or code outside `themes/<theme-id>/`.
