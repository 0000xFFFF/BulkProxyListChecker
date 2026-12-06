//! Everything read from or written to files: lists, exports and the CSV database.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::net::IpAddr;
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::config::{FOXYPROXY_FILE, PROTOCOLS};
use crate::geo;
use crate::util::{addresses, is_address, split};

// ---------- proxy list ----------

/// The proxies in a list file, one entry per protocol to test.
pub struct List {
    pub proxies: Vec<String>,
    /// addresses given without a protocol
    pub bare: HashSet<String>,
    pub duplicates: usize,
    pub invalid: usize,
}

/// Reads ip:port and protocol://ip:port lines, skipping comments and duplicates.
pub fn read_list(path: &str) -> io::Result<List> {
    // Read the list first, so a wrong path does not wipe earlier results.
    let text = fs::read_to_string(path)
        .map_err(|e| io::Error::new(e.kind(), format!("cannot read {path}: {e}")))?;

    let mut seen = HashSet::new();
    let mut proxies = Vec::new();
    let mut bare = HashSet::new();
    let (mut duplicates, mut invalid) = (0, 0);
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let candidates: Vec<String> = if split(line).is_some() {
            vec![line.to_string()]
        } else if is_address(line) {
            bare.insert(line.to_string());
            PROTOCOLS.iter().map(|p| format!("{p}://{line}")).collect()
        } else {
            invalid += 1;
            continue;
        };
        let before = proxies.len();
        for proxy in candidates {
            if seen.insert(proxy.clone()) {
                proxies.push(proxy);
            }
        }
        if proxies.len() == before {
            duplicates += 1;
        }
    }
    Ok(List {
        proxies,
        bare,
        duplicates,
        invalid,
    })
}

// ---------- exports ----------

/// One line of FoxyProxy's "Import Proxy List" URL format.
/// https://github.com/foxyproxy/firefox-extension/wiki/Import-Proxy-List
fn foxyproxy_line(proxy: &str, country: &str) -> Option<String> {
    let (protocol, address) = split(proxy)?;
    // keep any user:password out of the visible title
    let address = address.rsplit('@').next().unwrap_or(address);
    let label = protocol.to_uppercase();
    Some(format!("{proxy}?title={label}%20{address}{country}"))
}

/// Takes each proxy with its exit IP, which decides the country flag.
pub fn export_foxyproxy(proxies: &[(&str, Option<IpAddr>)]) -> io::Result<()> {
    println!();
    let geo = geo::Geo::open();
    let mut flagged = 0;
    let lines: Vec<String> = proxies
        .iter()
        .filter_map(|&(proxy, ip)| {
            let country = geo.as_ref().zip(ip).and_then(|(g, ip)| g.params(ip));
            flagged += usize::from(country.is_some());
            foxyproxy_line(proxy, country.as_deref().unwrap_or(""))
        })
        .collect();
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(FOXYPROXY_FILE, text)?;
    println!(
        "FoxyProxy list: {} proxies ({flagged} with country) saved to {FOXYPROXY_FILE}",
        lines.len()
    );
    Ok(())
}

/// working_<protocol>.txt holds plain address lines.
pub fn output_name(protocol: &str) -> String {
    format!("working_{protocol}.txt")
}

pub fn export_working(proxies: &[&str]) -> io::Result<()> {
    println!();
    for protocol in PROTOCOLS {
        let text: String = addresses(proxies, protocol)
            .map(|address| format!("{address}\n"))
            .collect();
        fs::write(output_name(protocol), &text)?;
        println!(
            "{} proxies saved to {}",
            text.lines().count(),
            output_name(protocol)
        );
    }
    Ok(())
}

// ---------- CSV database ----------

pub const HEADER: &str = "proxy,status,response_ms,exit_ip,same_ip,error,tested_at";

pub struct Record {
    proxy: String,
    pub ip: Option<IpAddr>,
    /// response time if working, time until giving up if not
    pub ms: u128,
    pub error: String,
}

impl Record {
    pub fn new(proxy: &str, result: Result<(IpAddr, Duration), String>, spent: Duration) -> Self {
        let (ip, time, error) = match result {
            Ok((ip, time)) => (Some(ip), time, String::new()),
            Err(error) => (None, spent, error),
        };
        Record {
            proxy: proxy.to_string(),
            ip,
            ms: time.as_millis(),
            error,
        }
    }

    fn to_csv(&self) -> String {
        let status = if self.ip.is_some() {
            "working"
        } else {
            "failed"
        };
        let exit_ip = self.ip.map(|ip| ip.to_string()).unwrap_or_default();
        // is the exit IP the same as the proxy's own address?
        let same_ip = match self.ip {
            Some(ip) => {
                let address = self.proxy.rsplit(['/', '@']).next().unwrap_or("");
                let host = address.rsplit_once(':').map_or(address, |(h, _)| h);
                if host == ip.to_string() { "yes" } else { "no" }
            }
            None => "",
        };
        let now = humantime::format_rfc3339_seconds(SystemTime::now());
        format!(
            "{},{status},{},{exit_ip},{same_ip},{},{now}\n",
            self.proxy, self.ms, self.error
        )
    }
}

/// Reads the whole file, checking that it really is a database.
pub fn read(path: &str) -> io::Result<String> {
    let text = fs::read_to_string(path)
        .map_err(|e| io::Error::new(e.kind(), format!("cannot read {path}: {e}")))?;
    // Refuse to use some other file, such as the proxy list.
    if !text.is_empty() && text.lines().next() != Some(HEADER) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{path} is not a bplc database"),
        ));
    }
    Ok(text)
}

/// The fields of every complete row.
pub fn rows(text: &str) -> impl Iterator<Item = (&str, Vec<&str>)> {
    // A line without its newline was cut off by a crash.
    let complete = &text[..text.rfind('\n').map_or(0, |i| i + 1)];
    complete.lines().skip(1).filter_map(|line| {
        let fields: Vec<&str> = line.split(',').collect();
        (fields.len() == HEADER.split(',').count()).then_some((line, fields))
    })
}

pub struct Db {
    file: File,
    /// proxy -> (was it working, exit IP)
    pub tested: HashMap<String, (bool, Option<IpAddr>)>,
}

impl Db {
    pub fn open(path: &str) -> io::Result<Db> {
        if let Some(dir) = Path::new(path).parent()
            && !dir.as_os_str().is_empty()
        {
            fs::create_dir_all(dir)?;
        }
        let old = match read(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        let tested = rows(&old)
            .map(|(_, f)| (f[0].to_string(), (f[1] == "working", f[3].parse().ok())))
            .collect();

        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        if old.is_empty() {
            writeln!(file, "{HEADER}")?;
        } else if !old.ends_with('\n') {
            writeln!(file)?;
        }
        Ok(Db { file, tested })
    }

    pub fn append(&mut self, record: &Record) -> io::Result<()> {
        self.file.write_all(record.to_csv().as_bytes())
    }
}
