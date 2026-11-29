use minijinja::context;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use stheno_storefront::render::environment;

struct Theme(PathBuf);

impl Theme {
    fn fixture() -> Self {
        static INDEX: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "stheno-core-partials-{}-{}",
            std::process::id(),
            INDEX.fetch_add(1, Ordering::Relaxed)
        ));
        let templates = path.join("templates");
        fs::create_dir_all(templates.join("core")).unwrap();
        fs::write(
            templates.join("layout.html.j2"),
            "<h1>{{ store.name }}</h1>{% include 'core/attribution.html.j2' %}",
        )
        .unwrap();
        fs::write(
            templates.join("core/attribution.html.j2"),
            "Not the engine partial",
        )
        .unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn render(&self, plan: &str, name: &str) -> String {
        environment(&self.0)
            .get_template("layout.html.j2")
            .unwrap()
            .render(context! { store => context! { plan, name } })
            .unwrap()
    }
}

impl Drop for Theme {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn attribution_shows_on_free_only() {
    let theme = Theme::fixture();
    assert!(theme.render("free", "Shop").contains("Powered by Vendryx"));
    assert!(!theme.render("pro", "Shop").contains("Powered by Vendryx"));
}

#[test]
fn theme_cannot_shadow_core_partial() {
    assert!(!Theme::fixture()
        .render("free", "Shop")
        .contains("Not the engine partial"));
}

#[test]
fn output_is_html_escaped() {
    assert!(Theme::fixture()
        .render("free", "<script>")
        .contains("&lt;script&gt;"));
}
