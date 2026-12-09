use std::collections::BTreeMap;
use url::Url;

use crate::models::{AccountProxyConfig, AccountProxyMode, GlobalProxySettings, DEFAULT_NO_PROXY};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProxy {
    pub proxy_url: Option<String>,
    pub no_proxy: String,
    pub mode_label: String,
}

pub fn normalize_proxy_url(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };

    let parsed = Url::parse(&candidate)
        .map_err(|e| format!("无效的代理地址: {e}"))?;

    let scheme = parsed.scheme().to_ascii_lowercase();
    match scheme.as_str() {
        "http" | "https" | "socks5" | "socks5h" | "socks4" | "socks4a" => {}
        other => {
            return Err(format!(
                "不支持的代理协议 \"{other}\"，仅支持 http://、https://、socks5://、socks5h://、socks4://"
            ));
        }
    }

    if parsed.host_str().is_none() || parsed.host_str() == Some("") {
        return Err("代理地址缺少主机名".to_string());
    }

    if parsed.port().is_none() {
        return Err("代理地址缺少端口号".to_string());
    }

    let mut out = parsed.to_string();
    if parsed.path() == "/" && parsed.query().is_none() && parsed.fragment().is_none() && out.ends_with('/') {
        out.pop();
    }

    Ok(Some(out))
}

pub fn normalize_no_proxy(raw: &str) -> String {
    let source = if raw.trim().is_empty() {
        DEFAULT_NO_PROXY
    } else {
        raw
    };

    let mut items: Vec<String> = Vec::new();
    for part in source.split([',', ';', '\n', ' ']) {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        if !items.iter().any(|existing| existing.eq_ignore_ascii_case(token)) {
            items.push(token.to_string());
        }
    }

    if items.is_empty() {
        DEFAULT_NO_PROXY.to_string()
    } else {
        items.join(",")
    }
}

pub fn mask_proxy_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(mut parsed) = Url::parse(trimmed) {
        if !parsed.username().is_empty() || parsed.password().is_some() {
            let _ = parsed.set_username("***");
            let _ = parsed.set_password(Some("***"));
        }
        let mut s = parsed.to_string();
        if s.ends_with('/') && parsed.path() == "/" {
            s.pop();
        }
        return s;
    }
    redact_embedded_url_credentials(trimmed)
}

fn redact_embedded_url_credentials(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(scheme_pos) = rest.find("://") {
        let after_scheme = scheme_pos + 3;
        out.push_str(&rest[..after_scheme]);
        let tail = &rest[after_scheme..];
        let seg_end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#'))
            .unwrap_or(tail.len());
        let authority = &tail[..seg_end];
        if let Some(at_pos) = authority.rfind('@') {
            out.push_str("***:***@");
            out.push_str(&authority[at_pos + 1..]);
        } else {
            out.push_str(authority);
        }
        rest = &tail[seg_end..];
    }
    out.push_str(rest);
    out
}

pub fn resolve_account_proxy(
    global: &GlobalProxySettings,
    account_proxy: &AccountProxyConfig,
) -> Result<ResolvedProxy, String> {
    match account_proxy.mode {
        AccountProxyMode::Direct => Ok(ResolvedProxy {
            proxy_url: None,
            no_proxy: normalize_no_proxy(&account_proxy.no_proxy),
            mode_label: "直连 (不使用代理)".to_string(),
        }),
        AccountProxyMode::Custom => {
            let normalized = normalize_proxy_url(&account_proxy.proxy_url)?;
            let no_proxy = if account_proxy.no_proxy.trim().is_empty() {
                normalize_no_proxy(&global.no_proxy)
            } else {
                normalize_no_proxy(&account_proxy.no_proxy)
            };
            let label = match &normalized {
                Some(url) => format!("独立代理: {}", mask_proxy_url(url)),
                None => "直连 (独立配置为空)".to_string(),
            };
            Ok(ResolvedProxy {
                proxy_url: normalized,
                no_proxy,
                mode_label: label,
            })
        }
        AccountProxyMode::Inherit => {
            let normalized = normalize_proxy_url(&global.proxy_url)?;
            let no_proxy = if account_proxy.no_proxy.trim().is_empty() {
                normalize_no_proxy(&global.no_proxy)
            } else {
                normalize_no_proxy(&format!("{},{}", global.no_proxy, account_proxy.no_proxy))
            };
            let label = match &normalized {
                Some(url) => format!("全局代理: {}", mask_proxy_url(url)),
                None => "跟随全局 (直连)".to_string(),
            };
            Ok(ResolvedProxy {
                proxy_url: normalized,
                no_proxy,
                mode_label: label,
            })
        }
    }
}

pub fn build_proxy_env_map(resolved: &ResolvedProxy) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Some(url) = &resolved.proxy_url {
        map.insert("HTTPS_PROXY".to_string(), url.clone());
        map.insert("HTTP_PROXY".to_string(), url.clone());
        map.insert("ALL_PROXY".to_string(), url.clone());
        map.insert("NO_PROXY".to_string(), resolved.no_proxy.clone());
    }
    map
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3EnvVarEntry {
    pub name: String,
    pub value: String,
    pub sensitive: bool,
}

pub fn build_t3_environment_entries(resolved: &ResolvedProxy) -> Vec<T3EnvVarEntry> {
    let mut entries = vec![T3EnvVarEntry {
        name: "AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(),
        value: "1".to_string(),
        sensitive: false,
    }];

    for (name, value) in build_proxy_env_map(resolved) {
        entries.push(T3EnvVarEntry {
            name,
            value,
            sensitive: false,
        });
    }

    entries
}
