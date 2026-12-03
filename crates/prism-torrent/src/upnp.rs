//! Port forwarding with UPnP IGD, for both kinds of router: `WANIPConnection` (cable, fibre)
//! and `WANPPPConnection` (PPPoE, most DSL). librqbit only looks for the first kind, so on a
//! PPPoE router the port never got forwarded and no peer could connect to us.
//!
//! Every [`RENEW`] it finds the router (SSDP), reads its description, and asks each WAN
//! connection service it offers to forward the port, TCP and UDP (uTP), to this PC. The lease
//! outlives the renewal, so the mapping never lapses while Prism runs and expires on its own
//! after Prism quits.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};

const SSDP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);
/// What to search for. Routers answer some and not others (a PPPoE Sagemcom answers the IGD,
/// the root device and WANPPPConnection, but not WANIPConnection).
const SEARCH: [&str; 5] = [
    "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
    "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
    "upnp:rootdevice",
];
const LEASE_SECS: u32 = 3600;
const RENEW: Duration = Duration::from_secs(20 * 60);
const RETRY: Duration = Duration::from_secs(2 * 60);
const TIMEOUT: Duration = Duration::from_secs(5);

/// Keeps `port` forwarded until the task is aborted. `mapped` says whether the last attempt
/// worked.
pub fn spawn(port: u16, mapped: Arc<AtomicBool>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let wait = match forward(port).await {
                Ok(n) => {
                    tracing::info!(port, services = n, "upnp: port forwarded");
                    mapped.store(true, Ordering::Relaxed);
                    RENEW
                }
                Err(e) => {
                    tracing::warn!(port, "upnp: port not forwarded: {e:#}");
                    mapped.store(false, Ordering::Relaxed);
                    RETRY
                }
            };
            tokio::time::sleep(wait).await;
        }
    })
}

/// One WAN connection service of a router: where to send its SOAP calls.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Service {
    kind: String,
    control: url::Url,
}

/// Forwards `port` (TCP and UDP) on every router service that accepts it; how many did.
async fn forward(port: u16) -> Result<usize> {
    let locations = discover().await?;
    if locations.is_empty() {
        bail!("no UPnP router answered (is UPnP on in the router?)");
    }
    let mut done = 0;
    let mut last_err = None;
    for loc in locations {
        let services = match describe(&loc).await {
            Ok(s) => s,
            Err(e) => {
                last_err = Some(e);
                continue;
            }
        };
        let Some(local) = local_ip_towards(&loc) else { continue };
        for svc in services {
            match map_both(&svc, port, local).await {
                Ok(()) => done += 1,
                Err(e) => last_err = Some(e.context(format!("{} at {}", svc.kind, svc.control))),
            }
        }
    }
    if done == 0 {
        return Err(last_err.unwrap_or_else(|| anyhow!("the router offers no WAN connection service")));
    }
    Ok(done)
}

/// Description URLs of the routers that answer an SSDP search.
async fn discover() -> Result<Vec<url::Url>> {
    // Bound to the address of the default route, so the search goes out on the LAN and not on
    // a VPN adapter (multicast follows the bound address on Windows).
    let bind = default_route_ip().unwrap_or(Ipv4Addr::UNSPECIFIED);
    let sock = UdpSocket::bind((bind, 0)).await.context("ssdp socket")?;
    for st in SEARCH {
        let msg = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n"
        );
        sock.send_to(msg.as_bytes(), SSDP).await.context("ssdp send")?;
    }
    let mut found: Vec<url::Url> = Vec::new();
    let mut buf = [0u8; 2048];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await {
        let reply = String::from_utf8_lossy(&buf[..n]);
        let Some(loc) = header(&reply, "location") else { continue };
        if let Ok(u) = url::Url::parse(loc.trim()) {
            if u.scheme() == "http" && !found.contains(&u) {
                found.push(u);
            }
        }
    }
    Ok(found)
}

/// The WAN connection services a router's description lists.
async fn describe(location: &url::Url) -> Result<Vec<Service>> {
    let (status, body) = http(location, None).await.context("read router description")?;
    if status != 200 {
        bail!("router description: HTTP {status}");
    }
    Ok(services(location, &body))
}

fn services(location: &url::Url, xml: &str) -> Vec<Service> {
    let base = tag(xml, "URLBase").and_then(|b| url::Url::parse(b.trim()).ok());
    let base = base.as_ref().unwrap_or(location);
    let mut out: Vec<Service> = Vec::new();
    for block in xml.split("<service>").skip(1) {
        let block = block.split("</service>").next().unwrap_or("");
        let (Some(kind), Some(control)) = (tag(block, "serviceType"), tag(block, "controlURL")) else { continue };
        let kind = kind.trim();
        if !(kind.contains(":WANIPConnection:") || kind.contains(":WANPPPConnection:")) {
            continue;
        }
        if let Ok(control) = base.join(control.trim()) {
            let svc = Service { kind: kind.to_string(), control };
            if !out.contains(&svc) {
                out.push(svc);
            }
        }
    }
    out
}

/// This PC's address on the internet-facing network (no packet is sent).
fn default_route_ip() -> Option<Ipv4Addr> {
    let sock = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.connect((Ipv4Addr::new(1, 1, 1, 1), 53)).ok()?;
    match sock.local_addr().ok()? {
        SocketAddr::V4(a) if !a.ip().is_unspecified() => Some(*a.ip()),
        _ => None,
    }
}

/// This PC's address on the network the router is on.
fn local_ip_towards(router: &url::Url) -> Option<Ipv4Addr> {
    let host: Ipv4Addr = router.host_str()?.parse().ok()?;
    let sock = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.connect((host, router.port_or_known_default().unwrap_or(80))).ok()?;
    match sock.local_addr().ok()? {
        SocketAddr::V4(a) => Some(*a.ip()),
        SocketAddr::V6(_) => None,
    }
}

async fn map_both(svc: &Service, port: u16, local: Ipv4Addr) -> Result<()> {
    for proto in ["TCP", "UDP"] {
        match add_mapping(svc, port, local, proto, LEASE_SECS).await {
            // 725 OnlyPermanentLeasesSupported: the router wants lease 0.
            Err(e) if e.to_string().contains("725") => add_mapping(svc, port, local, proto, 0).await?,
            r => r?,
        }
    }
    Ok(())
}

async fn add_mapping(svc: &Service, port: u16, local: Ipv4Addr, proto: &str, lease: u32) -> Result<()> {
    let args = format!(
        "<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>{proto}</NewProtocol>\
         <NewInternalPort>{port}</NewInternalPort><NewInternalClient>{local}</NewInternalClient><NewEnabled>1</NewEnabled>\
         <NewPortMappingDescription>Prism</NewPortMappingDescription><NewLeaseDuration>{lease}</NewLeaseDuration>"
    );
    let body = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:AddPortMapping xmlns:u=\"{kind}\">{args}</u:AddPortMapping></s:Body></s:Envelope>",
        kind = svc.kind
    );
    let action = format!("\"{}#AddPortMapping\"", svc.kind);
    let (status, reply) = http(&svc.control, Some((&action, &body))).await?;
    if status == 200 {
        return Ok(());
    }
    let code = tag(&reply, "errorCode").unwrap_or("?").trim().to_string();
    let desc = tag(&reply, "errorDescription").unwrap_or("").trim().to_string();
    bail!("AddPortMapping {proto}: HTTP {status}, error {code} {desc}")
}

/// A plain HTTP/1.1 GET, or a SOAP POST when `soap` is (action, body). Routers are on the
/// LAN: no proxy, no TLS. Returns the status and the body.
async fn http(url: &url::Url, soap: Option<(&str, &str)>) -> Result<(u16, String)> {
    let host = url.host_str().ok_or_else(|| anyhow!("no host in {url}"))?;
    let port = url.port_or_known_default().unwrap_or(80);
    let path = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    let req = match soap {
        None => format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"),
        Some((action, body)) => format!(
            "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: text/xml; charset=\"utf-8\"\r\n\
             SOAPAction: {action}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    };
    let raw = tokio::time::timeout(TIMEOUT, async {
        let mut s = TcpStream::connect((host, port)).await?;
        s.write_all(req.as_bytes()).await?;
        let mut raw = Vec::new();
        // Capped: a router description is a few kB.
        (&mut s).take(1 << 20).read_to_end(&mut raw).await?;
        Ok::<_, std::io::Error>(raw)
    })
    .await
    .context("router did not answer in time")??;
    parse_response(&raw)
}

fn parse_response(raw: &[u8]) -> Result<(u16, String)> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text.split_once("\r\n\r\n").ok_or_else(|| anyhow!("bad HTTP reply"))?;
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| anyhow!("bad HTTP status line"))?;
    let chunked = header(head, "transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    Ok((status, if chunked { dechunk(body) } else { body.to_string() }))
}

fn dechunk(mut body: &str) -> String {
    let mut out = String::new();
    while let Some((size, rest)) = body.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16) else { break };
        if n == 0 || rest.len() < n {
            out.push_str(&rest[..n.min(rest.len())]);
            break;
        }
        out.push_str(&rest[..n]);
        body = rest[n..].strip_prefix("\r\n").unwrap_or(&rest[n..]);
    }
    out
}

/// A header's value (name compared without case).
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// The text inside the first `<name>…</name>`, also with a namespace prefix (`<s:name>`).
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = xml[from..].find('<').map(|i| i + from) {
        let end = xml[i..].find('>')? + i;
        let open = &xml[i + 1..end];
        let local = open.split_whitespace().next().unwrap_or("");
        let local = local.rsplit(':').next().unwrap_or(local);
        if local == name && !open.starts_with('/') {
            let rest = &xml[end + 1..];
            let close = rest.find("</")?;
            return Some(&rest[..close]);
        }
        from = end + 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESC: &str = r#"<?xml version="1.0"?><root><device><deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:1</deviceType>
<serviceList><service><serviceType>urn:schemas-upnp-org:service:Layer3Forwarding:1</serviceType><controlURL>/l3f</controlURL></service></serviceList>
<deviceList><device><deviceList><device><serviceList>
<service><serviceType>urn:schemas-upnp-org:service:WANPPPConnection:1</serviceType><serviceId>x</serviceId><controlURL>/upnp/control/WANPPPConn1</controlURL></service>
<service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>http://10.0.0.1:5000/ipc</controlURL></service>
</serviceList></device></deviceList></device></deviceList></device></root>"#;

    #[test]
    fn finds_ppp_and_ip_connection_services() {
        let loc = url::Url::parse("http://10.100.102.1:49152/desc.xml").unwrap();
        let s = services(&loc, DESC);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].kind, "urn:schemas-upnp-org:service:WANPPPConnection:1");
        assert_eq!(s[0].control.as_str(), "http://10.100.102.1:49152/upnp/control/WANPPPConn1");
        assert_eq!(s[1].control.as_str(), "http://10.0.0.1:5000/ipc");
    }

    #[test]
    fn reads_soap_faults_and_chunked_replies() {
        let raw = b"HTTP/1.1 500 Internal Server Error\r\nTransfer-Encoding: chunked\r\n\r\n1b\r\n<s:Body><errorCode>725</err\r\n10\r\norCode></s:Body>\r\n0\r\n\r\n";
        let (status, body) = parse_response(raw).unwrap();
        assert_eq!(status, 500);
        assert_eq!(tag(&body, "errorCode"), Some("725"));
        assert_eq!(header("HTTP/1.1 200 OK\r\nLOCATION: http://x/d.xml", "location"), Some("http://x/d.xml"));
    }
}
