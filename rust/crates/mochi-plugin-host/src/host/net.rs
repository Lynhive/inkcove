//! 插件沙箱的受限网络请求：禁用自动重定向，并阻断回环/内网/链路本地 SSRF 目标。
use serde_json::{json, Map, Value};
use std::net::IpAddr;
use std::time::Duration;

#[derive(Debug, Default)]
struct PublicInternetResolver(ureq::unversioned::resolver::DefaultResolver);

impl ureq::unversioned::resolver::Resolver for PublicInternetResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let resolved = self.0.resolve(uri, config, timeout)?;
        let mut public = self.empty();
        for address in resolved.iter().copied() {
            if is_public_ip(address.ip()) {
                public.push(address);
            }
        }
        if public.is_empty() {
            Err(ureq::Error::HostNotFound)
        } else {
            Ok(public)
        }
    }
}

pub(super) fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0
                || a == 10
                || a == 127
                || (a == 100 && (64..=127).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 0 && c == 0)
                || (a == 192 && b == 0 && c == 2)
                || (a == 192 && b == 168)
                || (a == 198 && (b == 18 || b == 19))
                || (a == 198 && b == 51 && c == 100)
                || (a == 203 && b == 0 && c == 113)
                || a >= 224)
        }
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(mapped));
            }
            let segments = ip.segments();
            !(ip.is_unspecified()
                || ip.is_loopback()
                || (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || (segments[0] & 0xff00) == 0xff00
                || (segments[0] == 0x2001 && segments[1] == 0x0db8))
        }
    }
}

fn validate_public_url(parsed: &url::Url) -> Result<(), String> {
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(crate::tr("只支持 http/https", "Only http/https URLs are supported").into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(crate::tr(
            "net.fetch 不允许在 URL 中携带认证凭据",
            "net.fetch does not allow credentials in URLs",
        )
        .into());
    }
    match parsed.host() {
        Some(url::Host::Ipv4(ip)) => {
            if !is_public_ip(IpAddr::V4(ip)) {
                return Err(if crate::is_en() {
                    format!("Blocked loopback or private IP address: {ip}")
                } else {
                    format!("禁止访问本机或内网地址：{ip}")
                });
            }
        }
        Some(url::Host::Ipv6(ip)) => {
            if !is_public_ip(IpAddr::V6(ip)) {
                return Err(if crate::is_en() {
                    format!("Blocked loopback or private IP address: {ip}")
                } else {
                    format!("禁止访问本机或内网地址：{ip}")
                });
            }
        }
        Some(url::Host::Domain(domain)) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            if lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
            {
                return Err(if crate::is_en() {
                    format!("Blocked localhost or internal domain: {domain}")
                } else {
                    format!("禁止访问本机或内网域名：{domain}")
                });
            }
        }
        None => return Err(crate::tr("URL 缺少主机名", "URL is missing a host").into()),
    }
    Ok(())
}

pub(super) fn fetch(args: &Value) -> Result<Value, String> {
    let url = args
        .get("url")
        .and_then(Value::as_str)
        .ok_or(crate::tr("net.fetch 缺少 url", "net.fetch requires a url"))?;
    let parsed = url::Url::parse(url).map_err(|e| {
        if crate::is_en() {
            format!("Invalid URL: {e}")
        } else {
            format!("URL 无效：{e}")
        }
    })?;
    validate_public_url(&parsed)?;
    fetch_with_resolver(args, url, PublicInternetResolver::default())
}

fn fetch_with_resolver<R: ureq::unversioned::resolver::Resolver>(
    args: &Value,
    url: &str,
    resolver: R,
) -> Result<Value, String> {
    let method = args
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .to_ascii_uppercase();
    let timeout = args
        .get("timeoutMs")
        .and_then(Value::as_u64)
        .unwrap_or(15_000)
        .clamp(1, 30_000);
    let config = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .timeout_global(Some(Duration::from_millis(timeout)))
        // 禁止自动跟随重定向：防止借 301/302/307 绕过 capabilities.network 白名单或跳往内网。
        .max_redirects(0)
        // 不继承本机代理：防止通过本地代理把请求中转到 127.0.0.1 或内网服务。
        .proxy(None)
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::with_parts(
        config,
        ureq::unversioned::transport::DefaultConnector::default(),
        resolver,
    );
    let mut builder = ureq::http::Request::builder()
        .method(method.as_str())
        .uri(url);
    if let Some(headers) = args.get("headers").and_then(Value::as_object) {
        for (k, v) in headers {
            if let Some(v) = v.as_str() {
                builder = builder.header(k.as_str(), v);
            }
        }
    }
    let body = args
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let request = builder.body(body).map_err(|e| e.to_string())?;
    let mut response = agent.run(request).map_err(|e| {
        if crate::is_en() {
            format!("Request failed: {e}")
        } else {
            format!("请求失败：{e}")
        }
    })?;
    let status = response.status().as_u16();
    let headers: Map<String, Value> = response
        .headers()
        .iter()
        .filter_map(|(k, v)| {
            Some((
                k.as_str().to_owned(),
                Value::String(v.to_str().ok()?.to_owned()),
            ))
        })
        .collect();
    let text = response
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| {
            if crate::is_en() {
                format!("Failed to read response: {e}")
            } else {
                format!("读取响应失败：{e}")
            }
        })?;
    Ok(json!({ "status": status, "headers": headers, "body": text }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn blocks_loopback_private_link_local_and_metadata_targets() {
        for blocked in [
            "http://127.0.0.1:11434/api/tags",
            "http://[::1]:8080/",
            "http://[::ffff:127.0.0.1]:8080/",
            "http://localhost:3000/secret",
            "http://api.localhost/secret",
            "http://printer.local/",
            "http://10.0.0.1/admin",
            "http://172.16.0.1/admin",
            "http://192.168.1.1/admin",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/",
            "http://[fe80::1]/",
            "http://[fc00::1]/",
            "https://user:pass@example.com/",
            "file:///C:/Windows/win.ini",
        ] {
            let err = fetch(&json!({ "url": blocked }))
                .expect_err(&format!("expected SSRF block for {blocked}"));
            assert!(!err.is_empty(), "empty error for {blocked}");
        }
        assert!(is_public_ip("1.1.1.1".parse().unwrap()));
        assert!(is_public_ip("8.8.8.8".parse().unwrap()));
        assert!(is_public_ip("2606:4700:4700::1111".parse().unwrap()));
    }

    #[test]
    fn redirects_are_never_followed_automatically() {
        let redirect_target = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        redirect_target.set_nonblocking(true).unwrap();
        let target_url = format!("http://{}/internal", redirect_target.local_addr().unwrap());

        let origin = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let origin_url = format!("http://{}/start", origin.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let (mut stream, _) = origin.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            write!(
                stream,
                "HTTP/1.1 302 Found\r\nLocation: {target_url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        });

        let result = fetch_with_resolver(
            &json!({ "url": origin_url }),
            &origin_url,
            ureq::unversioned::resolver::DefaultResolver::default(),
        )
        .expect("302 response should be returned directly without following");
        handle.join().unwrap();

        assert_eq!(result["status"], 302);
        assert!(matches!(
            redirect_target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        ));
    }
}
