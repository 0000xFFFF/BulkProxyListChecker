//! Small helpers: parsing proxy lines and sorting results.

use std::fs;
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use crate::config::PROTOCOLS;
use crate::files::{HEADER, read, rows};

/// Splits `protocol://address`, accepting only the protocols we can test.
pub fn split(proxy: &str) -> Option<(&str, &str)> {
    let (protocol, address) = proxy.split_once("://")?;
    let valid = PROTOCOLS.contains(&protocol) && !address.is_empty() && !proxy.contains(',');
    valid.then_some((protocol, address))
}

/// A line without a protocol: host:port, optionally user:password@host:port.
pub fn is_address(line: &str) -> bool {
    let bad = |c: char| c.is_whitespace() || c == ',' || c == '/';
    !line.contains(bad)
        && line.rsplit_once(':').is_some_and(|(host, port)| {
            !host.is_empty() && port.parse::<u16>().is_ok_and(|p| p > 0)
        })
}

/// The addresses of one protocol, in the order given.
pub fn addresses<'a>(proxies: &'a [&str], protocol: &'a str) -> impl Iterator<Item = &'a str> {
    proxies
        .iter()
        .filter_map(|p| split(p))
        .filter(move |(found, _)| *found == protocol)
        .map(|(_, address)| address)
}

pub struct Sorted {
    /// where the sorted copy was written
    pub path: PathBuf,
    /// working proxies and their exit IPs, quickest first
    pub working: Vec<(String, Option<IpAddr>)>,
    pub failed: usize,
}

/// Writes <name>_sorted.csv: working before failed, each quickest first.
/// The database itself is left as it is.
pub fn sort(path: &str) -> io::Result<Sorted> {
    let text = read(path)?;
    let mut all: Vec<_> = rows(&text).collect();
    all.sort_by_key(|(_, f)| (f[1] != "working", f[2].parse::<u128>().unwrap_or(u128::MAX)));

    let source = Path::new(path);
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let target = source.with_file_name(format!("{stem}_sorted.csv"));
    let body: String = all.iter().map(|(line, _)| format!("{line}\n")).collect();
    fs::write(&target, format!("{HEADER}\n{body}"))?;

    let working: Vec<(String, Option<IpAddr>)> = all
        .iter()
        .filter(|(_, f)| f[1] == "working")
        .map(|(_, f)| (f[0].to_string(), f[3].parse().ok()))
        .collect();
    Ok(Sorted {
        path: target,
        failed: all.len() - working.len(),
        working,
    })
}
