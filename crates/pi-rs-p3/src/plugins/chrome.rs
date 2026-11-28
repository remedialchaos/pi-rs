//! The `chrome` plugin: static web shell, CSS tokens/reset, and chrome state.

pub const PAGE_CSS: &str = r#"@layer reset, elanor;"#;

pub const RESET_CSS: &str = r#"*, *::before, *::after { box-sizing: border-box; }
html { min-width: 20rem; height: 100%; }
body { height: 100%; margin: 0; }
#root { height: 100%; isolation: isolate; }
"#;

pub fn index_html(title: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title>\
         <link rel=\"stylesheet\" href=\"/page.css\"></head>\
         <body><div id=\"root\"></div></body></html>"
    )
}
