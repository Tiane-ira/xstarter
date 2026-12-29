use std::collections::{BTreeMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket};
use std::time::Duration;

use network_interface::{Addr, NetworkInterface, NetworkInterfaceConfig};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::AppError;
use crate::services::plugin_manager::current_host_version;

const DEFAULT_FETCH_TIMEOUT_MS: u64 = 10_000;
const MIN_FETCH_TIMEOUT_MS: u64 = 500;
const MAX_FETCH_TIMEOUT_MS: u64 = 30_000;
const MAX_FETCH_RESPONSE_BYTES: usize = 2 * 1024 * 1024; // 2 MiB

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NetworkIpv4Address {
    pub address: String,
    pub netmask: Option<String>,
    pub prefix_length: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NetworkIpv6Address {
    pub address: String,
    pub netmask: Option<String>,
    pub prefix_length: Option<u8>,
    pub is_link_local: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NetworkInterfaceInfo {
    pub name: String,
    pub mac: Option<String>,
    pub is_loopback: bool,
    pub is_virtual: bool,
    pub ipv4: Vec<NetworkIpv4Address>,
    pub ipv6: Vec<NetworkIpv6Address>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostNetworkInfo {
    pub hostname: String,
    pub primary_ipv4: Option<String>,
    pub primary_ipv6: Option<String>,
    pub interfaces: Vec<NetworkInterfaceInfo>,
}

pub fn ipv4_netmask_to_prefix(mask: Ipv4Addr) -> Option<u8> {
    let bits = u32::from(mask);
    let ones = bits.leading_ones();
    let expected = if ones == 0 { 0 } else { !0u32 << (32 - ones) };
    if bits == expected {
        Some(ones as u8)
    } else {
        None
    }
}

pub fn ipv6_netmask_to_prefix(mask: Ipv6Addr) -> Option<u8> {
    let bits = u128::from(mask);
    let ones = bits.leading_ones();
    let expected = if ones == 0 { 0 } else { !0u128 << (128 - ones) };
    if bits == expected {
        Some(ones as u8)
    } else {
        None
    }
}

pub fn is_ipv6_link_local(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xffc0) == 0xfe80
}

pub fn is_virtual_interface_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    const VIRTUAL_KEYWORDS: &[&str] = &[
        "vethernet",
        "hyper-v",
        "wsl",
        "docker",
        "vmware",
        "vmnet",
        "virtualbox",
        "vboxnet",
        "virbr",
        "veth",
        "br-",
        "tailscale",
        "zerotier",
        "clash",
        "mihomo",
        "sing-box",
        "wireguard",
        "wintun",
        "tap-",
        "tun",
        "utun",
        "awdl",
        "llw",
        "anpi",
        "hamachi",
        "radmin",
        "npcap",
        "teredo",
        "isatap",
        "podman",
        "flannel",
        "cni",
        "kube",
        "orbstack",
        "vpn",
        "virtual",
        "loopback",
    ];
    if VIRTUAL_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
        return true;
    }
    // Exact or prefix matches for short tunnel names like `wg0`, `zt0`, `lo`, `lo0`
    lower == "lo"
        || lower.starts_with("lo0")
        || (lower.starts_with("wg") && lower[2..].chars().all(|c| c.is_ascii_digit()))
        || (lower.starts_with("zt") && lower.len() >= 3)
}

fn normalize_mac(raw: Option<String>) -> Option<String> {
    let trimmed = raw?.trim().to_ascii_uppercase();
    if trimmed.is_empty()
        || trimmed == "00:00:00:00:00:00"
        || trimmed == "00-00-00-00-00-00"
    {
        return None;
    }
    Some(trimmed.replace('-', ":"))
}

fn detect_primary_ipv4_via_route() -> Option<String> {
    for target in ["8.8.8.8:80", "1.1.1.1:80"] {
        if let Ok(socket) = UdpSocket::bind("0.0.0.0:0") {
            if socket.connect(target).is_ok() {
                if let Ok(local) = socket.local_addr() {
                    if let IpAddr::V4(v4) = local.ip() {
                        if !v4.is_loopback() && !v4.is_unspecified() && !v4.is_link_local() {
                            return Some(v4.to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

fn detect_primary_ipv6_via_route() -> Option<String> {
    for target in ["[2001:4860:4860::8888]:80", "[2606:4700:4700::1111]:80"] {
        if let Ok(socket) = UdpSocket::bind("[::]:0") {
            if socket.connect(target).is_ok() {
                if let Ok(local) = socket.local_addr() {
                    if let IpAddr::V6(v6) = local.ip() {
                        if !v6.is_loopback()
                            && !v6.is_unspecified()
                            && !is_ipv6_link_local(v6)
                        {
                            return Some(v6.to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

pub fn collect_host_network_info() -> Result<HostNetworkInfo, AppError> {
    let raw_interfaces = NetworkInterface::show()
        .map_err(|e| AppError::Network(format!("Failed to enumerate network interfaces: {e}")))?;

    let mut interfaces: Vec<NetworkInterfaceInfo> = Vec::new();

    for iface in raw_interfaces {
        let mut ipv4 = Vec::new();
        let mut ipv6 = Vec::new();
        let mut seen_v4 = HashSet::new();
        let mut seen_v6 = HashSet::new();
        let mut all_loopback = true;

        for addr in iface.addr {
            match addr {
                Addr::V4(v4) => {
                    if !v4.ip.is_loopback() {
                        all_loopback = false;
                    }
                    let ip_str = v4.ip.to_string();
                    if seen_v4.insert(ip_str.clone()) {
                        let netmask = v4.netmask.map(|m| m.to_string());
                        let prefix_length = v4.netmask.and_then(ipv4_netmask_to_prefix);
                        ipv4.push(NetworkIpv4Address {
                            address: ip_str,
                            netmask,
                            prefix_length,
                        });
                    }
                }
                Addr::V6(v6) => {
                    if !v6.ip.is_loopback() {
                        all_loopback = false;
                    }
                    let ip_str = v6.ip.to_string();
                    if seen_v6.insert(ip_str.clone()) {
                        let netmask = v6.netmask.map(|m| m.to_string());
                        let prefix_length = v6.netmask.and_then(ipv6_netmask_to_prefix);
                        ipv6.push(NetworkIpv6Address {
                            address: ip_str,
                            netmask,
                            prefix_length,
                            is_link_local: is_ipv6_link_local(v6.ip),
                        });
                    }
                }
            }
        }

        if ipv4.is_empty() && ipv6.is_empty() {
            continue;
        }

        let is_loopback = all_loopback;
        let is_virtual = !is_loopback && is_virtual_interface_name(&iface.name);

        interfaces.push(NetworkInterfaceInfo {
            name: iface.name,
            mac: normalize_mac(iface.mac_addr),
            is_loopback,
            is_virtual,
            ipv4,
            ipv6,
        });
    }

    let primary_ipv4 = detect_primary_ipv4_via_route().or_else(|| {
        interfaces
            .iter()
            .filter(|i| !i.is_loopback && !i.is_virtual)
            .flat_map(|i| i.ipv4.iter())
            .find(|a| !a.address.starts_with("169.254."))
            .or_else(|| {
                interfaces
                    .iter()
                    .filter(|i| !i.is_loopback)
                    .flat_map(|i| i.ipv4.iter())
                    .find(|a| !a.address.starts_with("169.254."))
            })
            .map(|a| a.address.clone())
    });

    let primary_ipv6 = detect_primary_ipv6_via_route().or_else(|| {
        interfaces
            .iter()
            .filter(|i| !i.is_loopback && !i.is_virtual)
            .flat_map(|i| i.ipv6.iter())
            .find(|a| !a.is_link_local)
            .or_else(|| {
                interfaces
                    .iter()
                    .filter(|i| !i.is_loopback)
                    .flat_map(|i| i.ipv6.iter())
                    .find(|a| !a.is_link_local)
            })
            .map(|a| a.address.clone())
    });

    interfaces.sort_by(|a, b| {
        let a_primary = primary_ipv4
            .as_deref()
            .is_some_and(|p| a.ipv4.iter().any(|x| x.address == p));
        let b_primary = primary_ipv4
            .as_deref()
            .is_some_and(|p| b.ipv4.iter().any(|x| x.address == p));
        b_primary
            .cmp(&a_primary)
            .then_with(|| a.is_loopback.cmp(&b.is_loopback))
            .then_with(|| a.is_virtual.cmp(&b.is_virtual))
            .then_with(|| b.ipv4.is_empty().cmp(&a.ipv4.is_empty()).reverse())
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });

    let hostname = hostname::get()
        .ok()
        .and_then(|s| s.into_string().ok())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "localhost".to_string());

    Ok(HostNetworkInfo {
        hostname,
        primary_ipv4,
        primary_ipv6,
        interfaces,
    })
}

pub fn validate_fetch_url(raw: &str) -> Result<reqwest::Url, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Network("Fetch URL cannot be empty".to_string()));
    }
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|e| AppError::Network(format!("Invalid fetch URL: {e}")))?;
    match parsed.scheme() {
        "http" | "https" => Ok(parsed),
        scheme => Err(AppError::Network(format!(
            "Unsupported URL scheme '{scheme}': only http and https are allowed"
        ))),
    }
}

pub fn parse_fetch_method(raw: Option<&str>) -> Result<Method, AppError> {
    let upper = raw.unwrap_or("GET").trim().to_ascii_uppercase();
    match upper.as_str() {
        "GET" => Ok(Method::GET),
        "POST" => Ok(Method::POST),
        "PUT" => Ok(Method::PUT),
        "PATCH" => Ok(Method::PATCH),
        "DELETE" => Ok(Method::DELETE),
        "HEAD" => Ok(Method::HEAD),
        other => Err(AppError::Network(format!(
            "Unsupported HTTP method '{other}'"
        ))),
    }
}

pub async fn plugin_network_fetch(params: &Value) -> Result<Value, AppError> {
    let url_raw = params
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Internal("Missing 'url' parameter".to_string()))?;
    let url = validate_fetch_url(url_raw)?;

    let method = parse_fetch_method(params.get("method").and_then(Value::as_str))?;

    let timeout_ms = params
        .get("timeoutMs")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_FETCH_TIMEOUT_MS)
        .clamp(MIN_FETCH_TIMEOUT_MS, MAX_FETCH_TIMEOUT_MS);

    let mut header_map = HeaderMap::new();
    if let Some(headers_obj) = params.get("headers").and_then(Value::as_object) {
        for (k, v) in headers_obj {
            let Some(val_str) = v.as_str() else {
                continue;
            };
            let lower_k = k.to_ascii_lowercase();
            if lower_k == "host" || lower_k == "content-length" {
                continue;
            }
            let name = HeaderName::from_bytes(k.as_bytes())
                .map_err(|e| AppError::Network(format!("Invalid header name '{k}': {e}")))?;
            let value = HeaderValue::from_str(val_str)
                .map_err(|e| AppError::Network(format!("Invalid header value for '{k}': {e}")))?;
            header_map.insert(name, value);
        }
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .user_agent(format!("xstarter/{}", current_host_version()))
        .build()
        .map_err(|e| AppError::Network(format!("Failed to initialize HTTP client: {e}")))?;

    let mut req = client.request(method, url).headers(header_map);
    if let Some(body) = params.get("body").and_then(Value::as_str) {
        req = req.body(body.to_string());
    }

    let mut resp = req
        .send()
        .await
        .map_err(|e| AppError::Network(format!("HTTP request failed: {e}")))?;

    let status = resp.status();
    let final_url = resp.url().to_string();

    let mut resp_headers = BTreeMap::new();
    for (k, v) in resp.headers() {
        if let Ok(s) = v.to_str() {
            resp_headers.insert(k.as_str().to_ascii_lowercase(), s.to_string());
        }
    }

    let mut bytes = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| AppError::Network(format!("Failed to read HTTP response body: {e}")))?
    {
        if bytes.len() + chunk.len() > MAX_FETCH_RESPONSE_BYTES {
            return Err(AppError::Network(format!(
                "Response body exceeds maximum allowed size ({MAX_FETCH_RESPONSE_BYTES} bytes)"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }

    let body = String::from_utf8_lossy(&bytes).into_owned();

    Ok(json!({
        "status": status.as_u16(),
        "statusText": status.canonical_reason().unwrap_or(""),
        "ok": status.is_success(),
        "url": final_url,
        "headers": resp_headers,
        "body": body,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_ipv4_and_ipv6_netmasks_to_prefix_lengths() {
        assert_eq!(ipv4_netmask_to_prefix(Ipv4Addr::new(255, 255, 255, 0)), Some(24));
        assert_eq!(ipv4_netmask_to_prefix(Ipv4Addr::new(255, 255, 0, 0)), Some(16));
        assert_eq!(ipv4_netmask_to_prefix(Ipv4Addr::new(255, 255, 255, 255)), Some(32));
        assert_eq!(ipv4_netmask_to_prefix(Ipv4Addr::new(0, 0, 0, 0)), Some(0));
        assert_eq!(ipv4_netmask_to_prefix(Ipv4Addr::new(255, 0, 255, 0)), None);

        let v6_64: Ipv6Addr = "ffff:ffff:ffff:ffff::".parse().unwrap();
        assert_eq!(ipv6_netmask_to_prefix(v6_64), Some(64));
        let v6_128: Ipv6Addr = "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff".parse().unwrap();
        assert_eq!(ipv6_netmask_to_prefix(v6_128), Some(128));
    }

    #[test]
    fn detects_ipv6_link_local() {
        assert!(is_ipv6_link_local("fe80::1".parse().unwrap()));
        assert!(is_ipv6_link_local("febf::abcd".parse().unwrap()));
        assert!(!is_ipv6_link_local("240e:3b7::1".parse().unwrap()));
        assert!(!is_ipv6_link_local("::1".parse().unwrap()));
    }

    #[test]
    fn identifies_virtual_interface_names() {
        assert!(is_virtual_interface_name("vEthernet (WSL)"));
        assert!(is_virtual_interface_name("docker0"));
        assert!(is_virtual_interface_name("utun3"));
        assert!(is_virtual_interface_name("Tailscale"));
        assert!(is_virtual_interface_name("wg0"));
        assert!(is_virtual_interface_name("VMware Network Adapter VMnet8"));
        assert!(!is_virtual_interface_name("Wi-Fi"));
        assert!(!is_virtual_interface_name("Ethernet"));
        assert!(!is_virtual_interface_name("en0"));
        assert!(!is_virtual_interface_name("eth0"));
    }

    #[test]
    fn validates_fetch_urls_and_methods() {
        assert!(validate_fetch_url("https://api.ipify.org?format=json").is_ok());
        assert!(validate_fetch_url("http://ip-api.com/json").is_ok());
        assert!(validate_fetch_url("file:///etc/passwd").is_err());
        assert!(validate_fetch_url("ftp://example.com").is_err());
        assert!(validate_fetch_url("   ").is_err());

        assert_eq!(parse_fetch_method(None).unwrap(), Method::GET);
        assert_eq!(parse_fetch_method(Some("post")).unwrap(), Method::POST);
        assert!(parse_fetch_method(Some("TRACE")).is_err());
    }

    #[test]
    fn collects_local_host_network_info() {
        let info = collect_host_network_info().expect("collect host network info");
        assert!(!info.hostname.is_empty());
        assert!(!info.interfaces.is_empty());
    }
}
