//! Sending requests through a proxy.

use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use reqwest::{Proxy, redirect};

use crate::config::Config;
use crate::files::Record;

/// Does anything accept a connection there? Saves trying every protocol if not.
pub fn port_open(address: &str, cfg: &Config) -> bool {
    let host_port = address.rsplit('@').next().unwrap_or(address);
    let timeout = Duration::from_secs(cfg.connect_timeout);
    host_port.to_socket_addrs().is_ok_and(|mut found| {
        found.any(|socket| TcpStream::connect_timeout(&socket, timeout).is_ok())
    })
}

/// Returns the IP seen through the proxy, or a short reason for the failure.
pub fn request(proxy: &str, cfg: &Config) -> Result<(IpAddr, Duration), String> {
    // socks5h: the proxy resolves DNS, same as curl --socks5-hostname
    let proxy_url = match proxy.strip_prefix("socks5://") {
        Some(address) => format!("socks5h://{address}"),
        None => proxy.to_string(),
    };
    let client = Proxy::all(proxy_url)
        .and_then(|p| {
            Client::builder()
                .proxy(p)
                .connect_timeout(Duration::from_secs(cfg.connect_timeout))
                .timeout(Duration::from_secs(cfg.timeout))
                .redirect(redirect::Policy::none())
                .build()
        })
        .map_err(|_| "bad_proxy")?;

    let reason = |e: reqwest::Error| {
        if e.is_timeout() {
            "timeout"
        } else if e.is_connect() {
            "connect"
        } else {
            "request"
        }
    };

    let start = Instant::now();
    let response = client.get(&cfg.url).send().map_err(reason)?;
    if !response.status().is_success() {
        return Err(format!("http_{}", response.status().as_u16()));
    }
    let body = response.text().map_err(reason)?;
    let elapsed = start.elapsed();
    let ip = body.trim().parse().map_err(|_| "bad_reply")?;
    Ok((ip, elapsed))
}

pub fn check(proxy: &str, cfg: &Config) -> Record {
    let start = Instant::now();
    let result = request(proxy, cfg);
    Record::new(proxy, result, start.elapsed())
}
