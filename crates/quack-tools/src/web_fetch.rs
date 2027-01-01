//! Opt-in SSRF-protected HTTP fetch tool (`web_fetch`).
//!
//! Disabled by default (`[tools.web_fetch] enabled = false`) and unregistered whenever
//! `network.offline = true`. The HTTP/SSRF implementation is injected via [`WebFetcher`]
//! so `quack-tools` stays free of HTTP dependencies.

use std::fmt;

use futures::future::BoxFuture;
use quack_protocol::ApprovalRequest;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::registry::{Subject, Tool, ToolCtx, ToolKind, ToolOutput, arg_str, opt_u64};

/// Response returned by a [`WebFetcher`] implementation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebFetchResponse {
    pub final_url: String,
    pub status: u16,
    pub content_type: String,
    pub title: Option<String>,
    pub body: String,
    pub truncated: bool,
}

/// Engine-provided HTTP fetcher carrying SSRF checks, egress policy, and ledger recording.
pub trait WebFetcher: Send + Sync + fmt::Debug {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        max_chars: usize,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<WebFetchResponse, String>>;
}

pub(crate) struct WebFetch;

const DEFAULT_MAX_CHARS: usize = 24_000;
const HARD_MAX_CHARS: usize = 100_000;

impl Tool for WebFetch {
    fn name(&self) -> &str {
        "web_fetch"
    }

    fn kind(&self) -> ToolKind {
        ToolKind::ReadOnly
    }

    fn available(&self, ctx: &ToolCtx) -> bool {
        ctx.web_fetch.is_some()
    }

    fn description(&self, _ctx: &ToolCtx) -> String {
        "Fetch a public HTTP or HTTPS URL and return its text content. HTML is converted to \
         readable text. Blocks private, loopback, link-local, and metadata IP addresses unless \
         configured with tools.web_fetch.allow_private = true."
            .into()
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "The http:// or https:// URL to fetch."
                },
                "max_chars": {
                    "type": "integer",
                    "description": "Maximum characters of body text to return (default 24000, max 100000)."
                }
            },
            "required": ["url"]
        })
    }

    fn subject(&self, args: &Value, _ctx: &ToolCtx) -> Result<Subject, String> {
        let url = arg_str(args, &["url", "uri"])?.trim();
        if url.is_empty() {
            return Err("`url` cannot be empty".into());
        }
        Ok(Subject::WebFetch(url.to_owned()))
    }

    fn summary(&self, args: &Value, _ctx: &ToolCtx) -> String {
        let url = arg_str(args, &["url", "uri"]).unwrap_or("?");
        format!("web_fetch {url}")
    }

    fn preview(&self, args: &Value, _ctx: &ToolCtx) -> Result<ApprovalRequest, String> {
        let url = arg_str(args, &["url", "uri"])?.trim();
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(format!(
                "web_fetch only allows http:// or https:// URLs (got `{url}`)"
            ));
        }
        Ok(ApprovalRequest::Tool {
            name: "web_fetch".into(),
            arguments: url.to_owned(),
        })
    }

    fn run<'a>(&'a self, args: Value, ctx: &'a ToolCtx) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move {
            let Some(fetcher) = &ctx.web_fetch else {
                return ToolOutput::error(
                    "web_fetch is disabled (enable [tools.web_fetch] enabled = true and ensure network.offline = false)",
                );
            };
            let url = match arg_str(&args, &["url", "uri"]) {
                Ok(u) => u.trim().to_owned(),
                Err(e) => return ToolOutput::error(e),
            };
            let max_chars = opt_u64(&args, &["max_chars", "max_length"])
                .and_then(|n| usize::try_from(n).ok())
                .map_or(DEFAULT_MAX_CHARS, |n| n.clamp(256, HARD_MAX_CHARS));
            match fetcher.fetch(&url, max_chars, ctx.cancel.clone()).await {
                Ok(resp) => {
                    let redirected = resp.final_url != url;
                    let media_type = short_media_type(&resp.content_type);
                    let char_count = compact_chars(resp.body.chars().count());
                    let title = resp
                        .title
                        .as_deref()
                        .map(str::trim)
                        .filter(|t| !t.is_empty());

                    let mut header = format!("URL: {}", resp.final_url);
                    if let Some(t) = title {
                        header.push_str(&format!("\nTitle: {t}"));
                    }
                    header.push_str(&format!(
                        "\nStatus: {}\nContent-Type: {}",
                        resp.status, resp.content_type
                    ));
                    if resp.truncated {
                        header.push_str("\n[Output truncated]");
                    }
                    let model = format!("{header}\n\n{}", resp.body);

                    let mut summary = format!("fetched · {}", resp.status);
                    if let Some(t) = title {
                        summary.push_str(&format!(" · \"{}\"", clip_chars(t, 60)));
                    }
                    if !media_type.is_empty() {
                        summary.push_str(&format!(" · {media_type}"));
                    }
                    summary.push_str(&format!(" · {char_count} chars"));
                    if resp.truncated {
                        summary.push_str(" · truncated");
                    }
                    if redirected {
                        summary.push_str(&format!(" · redirected → {}", resp.final_url));
                    }

                    let mut detail = format!("Fetched: {}\n", resp.final_url);
                    if let Some(t) = title {
                        detail.push_str(&format!("Title: {t}\n"));
                    }
                    if redirected {
                        detail.push_str(&format!("Redirected-From: {url}\n"));
                    }
                    detail.push_str(&format!(
                        "Status: {} · {} · {} chars{}",
                        resp.status,
                        if media_type.is_empty() {
                            "unknown"
                        } else {
                            media_type
                        },
                        char_count,
                        if resp.truncated { " · truncated" } else { "" },
                    ));
                    let excerpt = clip_chars(resp.body.trim(), 2_000);
                    if !excerpt.is_empty() {
                        detail.push_str("\n\n");
                        detail.push_str(&excerpt);
                    }
                    ToolOutput::ok(model, summary).with_detail(detail)
                }
                Err(e) => ToolOutput::error(e),
            }
        })
    }
}

fn short_media_type(content_type: &str) -> &str {
    content_type.split(';').next().unwrap_or_default().trim()
}

fn compact_chars(n: usize) -> String {
    if n < 1_000 {
        n.to_string()
    } else if n < 100_000 {
        let s = format!("{:.1}", n as f64 / 1_000.0);
        format!("{}k", s.trim_end_matches('0').trim_end_matches('.'))
    } else {
        format!("{}k", (n + 500) / 1_000)
    }
}

fn clip_chars(s: &str, max: usize) -> String {
    let mut iter = s.char_indices();
    if let Some((idx, _)) = iter.nth(max) {
        format!("{}…", s[..idx].trim_end())
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::test_ctx;

    #[derive(Debug)]
    struct StubFetcher;

    impl WebFetcher for StubFetcher {
        fn fetch<'a>(
            &'a self,
            url: &'a str,
            _max_chars: usize,
            _cancel: CancellationToken,
        ) -> BoxFuture<'a, Result<WebFetchResponse, String>> {
            let url = url.to_owned();
            Box::pin(async move {
                Ok(WebFetchResponse {
                    final_url: url,
                    status: 200,
                    content_type: "text/plain; charset=utf-8".into(),
                    title: None,
                    body: "hello world".into(),
                    truncated: false,
                })
            })
        }
    }

    #[tokio::test]
    async fn hidden_when_disabled_and_runs_when_enabled() {
        let mut ctx = test_ctx();
        assert!(!WebFetch.available(&ctx));
        ctx.web_fetch = Some(std::sync::Arc::new(StubFetcher));
        assert!(WebFetch.available(&ctx));

        assert!(
            WebFetch
                .preview(&json!({"url": "file:///etc/passwd"}), &ctx)
                .is_err()
        );
        let out = WebFetch
            .run(json!({"url": "https://example.com/docs"}), &ctx)
            .await;
        assert!(out.ok, "{out:?}");
        assert!(out.model.contains("hello world"));
        assert!(
            out.summary
                .contains("fetched · 200 · text/plain · 11 chars"),
            "{out:?}"
        );
        let detail = out.detail.expect("detail populated");
        assert!(
            detail.contains("Fetched: https://example.com/docs"),
            "{detail}"
        );
        assert!(detail.contains("hello world"), "{detail}");
    }

    #[derive(Debug)]
    struct RedirectFetcher;

    impl WebFetcher for RedirectFetcher {
        fn fetch<'a>(
            &'a self,
            _url: &'a str,
            _max_chars: usize,
            _cancel: CancellationToken,
        ) -> BoxFuture<'a, Result<WebFetchResponse, String>> {
            Box::pin(async move {
                Ok(WebFetchResponse {
                    final_url: "https://docs.rs/tokio/1.44.0/tokio/".into(),
                    status: 200,
                    content_type: "text/html; charset=utf-8".into(),
                    title: Some("tokio - Rust".into()),
                    body: "a".repeat(8_400),
                    truncated: true,
                })
            })
        }
    }

    #[tokio::test]
    async fn rich_summary_and_detail_report_title_redirect_and_truncation() {
        let mut ctx = test_ctx();
        ctx.web_fetch = Some(std::sync::Arc::new(RedirectFetcher));
        let out = WebFetch
            .run(json!({"url": "https://docs.rs/tokio/latest/tokio/"}), &ctx)
            .await;
        assert!(out.ok, "{out:?}");
        assert!(out.model.contains("Title: tokio - Rust"), "{}", out.model);
        assert!(
            out.summary.contains("fetched · 200 · \"tokio - Rust\" · text/html · 8.4k chars · truncated · redirected → https://docs.rs/tokio/1.44.0/tokio/"),
            "{}",
            out.summary
        );
        let detail = out.detail.expect("detail populated");
        assert!(
            detail.contains("Fetched: https://docs.rs/tokio/1.44.0/tokio/"),
            "{detail}"
        );
        assert!(detail.contains("Title: tokio - Rust"), "{detail}");
        assert!(
            detail.contains("Redirected-From: https://docs.rs/tokio/latest/tokio/"),
            "{detail}"
        );
        assert!(
            detail.contains("Status: 200 · text/html · 8.4k chars · truncated"),
            "{detail}"
        );
    }
}
