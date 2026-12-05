//! Append-only CSV of tested proxies.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const HEADER: &str = "proxy,status,response_ms,exit_ip,same_ip,error,tested_at";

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
                if host == ip.to_string() {
                    "yes"
                } else {
                    "no"
                }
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

pub struct Sorted {
    /// where the sorted copy was written
    pub path: PathBuf,
    /// working proxies and their exit IPs, quickest first
    pub working: Vec<(String, Option<IpAddr>)>,
    pub failed: usize,
}

/// Reads the whole file, checking that it really is a database.
fn read(path: &str) -> io::Result<String> {
    let text = fs::read_to_string(path)
        .map_err(|e| io::Error::new(e.kind(), format!("cannot read {path}: {e}")))?;
    // Refuse to use some other file, such as the proxy list.
    if !text.is_empty() && text.lines().next() != Some(HEADER) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{path} is not a proxyme database"),
        ));
    }
    Ok(text)
}

/// The fields of every complete row.
fn rows(text: &str) -> impl Iterator<Item = (&str, Vec<&str>)> {
    // A line without its newline was cut off by a crash.
    let complete = &text[..text.rfind('\n').map_or(0, |i| i + 1)];
    complete.lines().skip(1).filter_map(|line| {
        let fields: Vec<&str> = line.split(',').collect();
        (fields.len() == HEADER.split(',').count()).then_some((line, fields))
    })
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

pub struct Db {
    file: File,
    /// proxy -> (was it working, exit IP)
    pub tested: HashMap<String, (bool, Option<IpAddr>)>,
}

impl Db {
    pub fn open(path: &str) -> io::Result<Db> {
        if let Some(dir) = Path::new(path).parent() {
            if !dir.as_os_str().is_empty() {
                fs::create_dir_all(dir)?;
            }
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
