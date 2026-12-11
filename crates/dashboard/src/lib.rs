#![forbid(unsafe_code)]
//! Embedded dashboard assets and server-side rendering helpers.
//!
//! The UI is a static HTML/CSS/JS bundle built from `crates/dashboard-ui/dist` and
//! embedded at compile time, so the binary needs no Node or wasm toolchain. The hub
//! serves it from the same origin as the API with a strict CSP.

use rust_embed::Embed;

#[derive(Embed)]
#[folder = "../dashboard-ui/dist"]
struct Assets;

/// The dashboard shell. It renders the app from the JSON API; there is no server-side
/// template of user content.
pub fn index_html() -> String {
    match Assets::get("index.html") {
        Some(file) => String::from_utf8_lossy(&file.data).into_owned(),
        None => "<!doctype html><title>warroom</title><p>dashboard not built".to_string(),
    }
}

/// One embedded asset by request path (no leading slash). Returns its MIME type.
pub fn asset(path: &str) -> Option<(String, Vec<u8>)> {
    if path.is_empty() || path.contains("..") || path.starts_with('/') {
        return None;
    }
    let file = Assets::get(path)?;
    let mime = mime_guess::from_path(path)
        .first_or_octet_stream()
        .to_string();
    Some((mime, file.data.into_owned()))
}

/// Every embedded path, for `warroom doctor` and tests.
pub fn asset_paths() -> Vec<String> {
    Assets::iter().map(|p| p.to_string()).collect()
}

/// Markdown -> safe HTML. Escapes first, then emits only the tags this function
/// creates; no raw HTML from the input ever survives.
pub fn render_markdown(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    let mut in_code = false;
    for line in input.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            out.push_str(if in_code {
                "<pre><code>"
            } else {
                "</code></pre>"
            });
            out.push('\n');
            continue;
        }
        if in_code {
            out.push_str(&escape_html(line));
            out.push('\n');
            continue;
        }
        let escaped = escape_html(line);
        let escaped = inline_markdown(&escaped);
        if let Some(rest) = escaped.strip_prefix("### ") {
            out.push_str(&format!("<h3>{rest}</h3>"));
        } else if let Some(rest) = escaped.strip_prefix("## ") {
            out.push_str(&format!("<h2>{rest}</h2>"));
        } else if let Some(rest) = escaped.strip_prefix("# ") {
            out.push_str(&format!("<h1>{rest}</h1>"));
        } else if let Some(rest) = escaped.strip_prefix("- ") {
            out.push_str(&format!("<li>{rest}</li>"));
        } else {
            out.push_str(&format!("<p>{escaped}</p>"));
        }
        out.push('\n');
    }
    if in_code {
        out.push_str("</code></pre>");
    }
    out
}

fn inline_markdown(escaped: &str) -> String {
    // Links are restricted to http(s) and are emitted from escaped parts only.
    let mut out = String::with_capacity(escaped.len());
    let mut rest = escaped;
    while let Some(start) = rest.find('[') {
        let Some(mid) = rest[start..].find("](") else {
            break;
        };
        let mid = start + mid;
        let Some(end) = rest[mid + 2..].find(')') else {
            break;
        };
        let end = mid + 2 + end;
        let text = &rest[start + 1..mid];
        let url = &rest[mid + 2..end];
        if url.starts_with("http://") || url.starts_with("https://") {
            out.push_str(&rest[..start]);
            out.push_str(&format!(
                "<a href=\"{url}\" rel=\"noreferrer noopener\">{text}</a>"
            ));
            rest = &rest[end + 1..];
        } else {
            out.push_str(&rest[..start + 1]);
            rest = &rest[start + 1..];
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("`", "").replace("&**", "&")
}

pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `<…>` in the output must be one of the tags the renderer itself emits,
    /// and a link must have exactly its two attribute quotes.
    fn assert_only_generated_tags(html: &str) {
        const ALLOWED: &[&str] = &[
            "<p>", "</p>", "<h1>", "</h1>", "<h2>", "</h2>", "<h3>", "</h3>", "<li>", "</li>",
            "<pre>", "</pre>", "<code>", "</code>", "</a>",
        ];
        let mut rest = html;
        while let Some(i) = rest.find('<') {
            let end = rest[i..].find('>').unwrap_or(rest.len() - 1) + i;
            let tag = &rest[i..=end];
            if tag.starts_with("<a href=\"http") {
                // The href ends at its first quote, so a balanced, fixed suffix proves
                // the input could not add an attribute.
                assert!(
                    tag.ends_with("\" rel=\"noreferrer noopener\">"),
                    "attribute breakout in {tag}"
                );
            } else {
                assert!(ALLOWED.contains(&tag), "unexpected tag {tag} in {html}");
            }
            rest = &rest[end + 1..];
        }
    }

    #[test]
    fn markdown_never_emits_input_markup() {
        let payloads = [
            "<script>alert(1)</script>",
            "<img src=x onerror=alert(1)>",
            "[x](javascript:alert(1))",
            "[x](https://ok.example/)",
            "**bold** and `code`",
            "# h1\n## h2\n### h3\n- item",
            "```\n<script>\n```",
            "[a](https://e/\" onmouseover=\"x)",
            "<a href=\"https://evil\">click</a>",
            "&lt;script&gt;",
        ];
        for p in payloads {
            let html = render_markdown(p);
            assert_only_generated_tags(&html);
            assert!(!html.contains("href=\"javascript:"), "{p} -> {html}");
        }
        assert!(
            render_markdown("[x](https://ok.example/)").contains("href=\"https://ok.example/\"")
        );
        // Escaping happens before inline formatting, so markup in the input is inert.
        assert_eq!(render_markdown("<b>x</b>"), "<p>&lt;b&gt;x&lt;/b&gt;</p>\n");
    }

    #[test]
    fn index_is_embedded_and_paths_cannot_escape() {
        assert!(index_html().contains("<html"));
        assert!(asset("../Cargo.toml").is_none());
        assert!(asset("/etc/passwd").is_none());
        assert!(asset_paths().iter().any(|p| p == "index.html"));
    }
}

#[cfg(test)]
mod ui_tests {
    use super::*;

    #[test]
    fn the_shipped_ui_never_uses_dangerous_dom_sinks() {
        let (_, js) = asset("app.js").expect("app.js is embedded");
        let js = String::from_utf8_lossy(&js);
        for banned in [
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "eval(",
            "document.write",
            "new Function",
        ] {
            assert!(!js.contains(banned), "app.js uses {banned}");
        }
        let html = index_html();
        assert!(
            !html.contains("<script>"),
            "no inline script under script-src 'self'"
        );
        assert!(!html.contains("onclick="), "no inline handlers");
    }
    #[test]
    fn operator_panel_and_factory_palette_are_shipped() {
        let (_, css) = asset("styles.css").expect("styles.css is embedded");
        let css = String::from_utf8_lossy(&css);
        assert!(css.contains("#ee6018"), "factory accent token shipped");
        assert!(
            css.contains(".operator-panel"),
            "operator panel styles shipped"
        );
        let (_, js) = asset("app.js").expect("app.js is embedded");
        let js = String::from_utf8_lossy(&js);
        assert!(
            js.contains("operator-panel"),
            "operator panel wiring shipped"
        );
        assert!(
            js.contains("warroom.operators"),
            "operator panel persistence shipped"
        );
        assert!(
            index_html().contains("id=\"operator-panel\""),
            "operator panel markup shipped"
        );
    }

    #[test]
    fn proposal_reveal_is_shipped() {
        let (_, js) = asset("app.js").expect("app.js is embedded");
        let js = String::from_utf8_lossy(&js);
        assert!(
            js.contains("plaintext_base64"),
            "proposal reveal handling shipped"
        );
        assert!(
            js.contains("sandbox_profile"),
            "sandbox profile badge shipped"
        );
        assert!(
            index_html().contains("op-pulltab"),
            "chat pull-tab markup shipped"
        );
    }

    #[test]
    fn a11y_floor_is_shipped() {
        let (_, css) = asset("styles.css").expect("styles.css is embedded");
        let css = String::from_utf8_lossy(&css);
        assert!(
            css.contains("prefers-reduced-motion"),
            "reduced-motion floor shipped"
        );
        assert!(css.contains(".sr-only"), "sr-only utility shipped");
        let (_, js) = asset("app.js").expect("app.js is embedded");
        let js = String::from_utf8_lossy(&js);
        assert!(js.contains("sr-only"), "sr-only status text shipped");
    }

    #[test]
    fn named_themes_ship_accents_and_halftones() {
        let (_, css) = asset("styles.css").expect("styles.css is embedded");
        let css = String::from_utf8_lossy(&css);
        for (name, accent, png) in [
            ("fern", "#74a57f", "halftone-fern.png"),
            ("glacier", "#b9d6f2", "halftone-glacier.png"),
            ("ember", "#f24333", "halftone-ember.png"),
            ("slate", "#4a4e69", "halftone-slate.png"),
            ("rose", "#db7f8e", "halftone-rose.png"),
            ("abyss", "#004643", "halftone-abyss.png"),
            ("matcha", "#88d498", "halftone-matcha.png"),
        ] {
            assert!(
                css.contains(&format!("[data-theme=\"{name}\"]{{--accent:{accent}")),
                "{name} accent override shipped"
            );
            assert!(css.contains(png), "{name} halftone referenced");
            let (mime, bytes) = asset(png).unwrap_or_else(|| panic!("{png} embedded"));
            assert_eq!(mime, "image/png");
            assert!(!bytes.is_empty(), "{png} non-empty");
        }
        let (_, js) = asset("app.js").expect("app.js is embedded");
        let js = String::from_utf8_lossy(&js);
        assert!(js.contains("warroom.theme"), "theme persistence shipped");
        assert!(js.contains("applyTheme"), "theme application shipped");
        assert!(
            index_html().contains("id=\"theme-picker\""),
            "theme picker markup shipped"
        );
    }

    #[test]
    fn agent_activity_timeline_is_shipped() {
        let (_, js) = asset("app.js").expect("app.js is embedded");
        let js = String::from_utf8_lossy(&js);
        assert!(js.contains("View activity"), "activity toggle shipped");
        assert!(js.contains("loadAllActivity"), "activity loader shipped");
        assert!(js.contains("agent-card-"), "per-agent cards shipped");
        let (_, css) = asset("styles.css").expect("styles.css is embedded");
        let css = String::from_utf8_lossy(&css);
        assert!(css.contains(".act-steps"), "timeline styles shipped");
        assert!(css.contains(".agent-card"), "card grid shipped");
        assert!(
            css.contains(".act-step-head"),
            "collapsible step heads shipped"
        );
        assert!(css.contains("#view-roster"), "borderless roster shipped");
        assert!(js.contains("renderChat"), "direct chat view shipped");
        assert!(js.contains("sendChat"), "glass composer shipped");
        assert!(css.contains("#view-chat"), "chat view styles shipped");
        assert!(css.contains("backdrop-filter"), "glass blur shipped");
    }

    #[test]
    fn every_asset_has_a_real_mime_type() {
        for path in asset_paths() {
            let (mime, bytes) = asset(&path).unwrap();
            assert!(!bytes.is_empty(), "{path} is empty");
            assert_ne!(mime, "application/octet-stream", "{path} has no known type");
        }
    }
}
