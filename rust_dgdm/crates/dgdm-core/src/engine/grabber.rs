use crate::config::DEFAULT_USER_AGENT;
use crate::utils::{detect_category, infer_filename_from_url};
use anyhow::{anyhow, Result};
use reqwest::header::{COOKIE, USER_AGENT};
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrawledLink {
    pub url: String,
    pub filename: String,
    pub category: String,
    pub kind: String,
}

pub async fn crawl_page_links(
    client: &reqwest::Client,
    page_url: &str,
    user_agent: &str,
    cookies: &str,
) -> Result<Vec<CrawledLink>> {
    let ua = if user_agent.is_empty() {
        DEFAULT_USER_AGENT
    } else {
        user_agent
    };
    let mut req = client
        .get(page_url)
        .header(USER_AGENT, ua)
        .timeout(Duration::from_secs(20));
    if !cookies.is_empty() {
        req = req.header(COOKIE, cookies);
    }
    let resp = req.send().await?;
    let status = resp.status();
    if status.as_u16() >= 400 {
        return Err(anyhow!("Page returned HTTP {}", status.as_u16()));
    }
    let final_url = resp.url().clone();
    let html_text = resp.text().await?;

    let doc = Html::parse_document(&html_text);
    let mut found: Vec<(String, &'static str)> = Vec::new();

    if let Ok(sel) = Selector::parse("a[href]") {
        for el in doc.select(&sel) {
            if let Some(href) = el.value().attr("href") {
                if let Ok(u) = final_url.join(href) {
                    found.push((u.to_string(), "link"));
                }
            }
        }
    }
    if let Ok(sel) = Selector::parse("video[src], source[src]") {
        for el in doc.select(&sel) {
            if let Some(src) = el.value().attr("src") {
                if let Ok(u) = final_url.join(src) {
                    found.push((u.to_string(), "video"));
                }
            }
        }
    }
    if let Ok(sel) = Selector::parse("audio[src]") {
        for el in doc.select(&sel) {
            if let Some(src) = el.value().attr("src") {
                if let Ok(u) = final_url.join(src) {
                    found.push((u.to_string(), "audio"));
                }
            }
        }
    }
    if let Ok(sel) = Selector::parse("img[src]") {
        for el in doc.select(&sel) {
            if let Some(src) = el.value().attr("src") {
                if let Ok(u) = final_url.join(src) {
                    found.push((u.to_string(), "image"));
                }
            }
        }
    }

    let mut seen = HashSet::new();
    let mut results = Vec::new();
    for (raw_url, kind) in found {
        let Ok(parsed) = Url::parse(&raw_url) else {
            continue;
        };
        if !matches!(parsed.scheme(), "http" | "https" | "magnet") {
            continue;
        }
        let clean_url = raw_url.split('#').next().unwrap_or("").to_string();
        if !seen.insert(clean_url.clone()) {
            continue;
        }
        let fname = infer_filename_from_url(&clean_url, "", "");
        let cat = detect_category(&fname, &clean_url);
        let has_ext = Path::new(&fname).extension().is_some();
        if kind == "link"
            && !has_ext
            && !clean_url.starts_with("magnet:")
            && !clean_url.to_lowercase().contains("download")
        {
            continue;
        }
        results.push(CrawledLink {
            url: clean_url,
            filename: fname,
            category: cat,
            kind: kind.to_string(),
        });
    }

    Ok(results)
}
