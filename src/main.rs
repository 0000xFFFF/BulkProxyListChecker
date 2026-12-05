//! Multithreaded HTTP / HTTPS / SOCKS4 / SOCKS5 proxy tester.

mod db;
mod geo;

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, IsTerminal, Write};
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use reqwest::{redirect, Proxy};

const USAGE: &str = "Usage: proxyme [options]
  -l, --list FILE          protocol://ip:port per line (default: lists/all.txt)
      --db [FILE]          record results, skip already tested (default: lists/tested.csv)
      --sort               no testing: save the database sorted, quickest first
  -t, --threads N          parallel checks (default: 50)
      --timeout SECS       max time per proxy (default: 12)
      --connect-timeout S  connect time (default: 5)
      --url URL            URL that returns your IP (default: https://api.ipify.org)
  -w, --working-only       hide FAILED lines
      --export-working     save working proxies to working_<protocol>.txt
      --export-foxyproxy   save working proxies to foxyproxy.txt for FoxyProxy import
  -h, --help               show this help";

const DEFAULT_DB: &str = "lists/tested.csv";
const FOXYPROXY_FILE: &str = "foxyproxy.txt";
const PROTOCOLS: [&str; 4] = ["http", "https", "socks4", "socks5"];

struct Config {
    list: String,
    db: Option<String>,
    sort: bool,
    threads: usize,
    timeout: u64,
    connect_timeout: u64,
    url: String,
    working_only: bool,
    export_working: bool,
    export_foxyproxy: bool,
}

fn parse_args() -> Result<Config, String> {
    let mut cfg = Config {
        list: "lists/all.txt".into(),
        db: None,
        sort: false,
        threads: 50,
        timeout: 12,
        connect_timeout: 5,
        url: "https://api.ipify.org".into(),
        working_only: false,
        export_working: false,
        export_foxyproxy: false,
    };
    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        // --db takes an optional file name
        if arg == "--db" {
            let file = args.next_if(|a| !a.starts_with('-'));
            cfg.db = Some(file.unwrap_or_else(|| DEFAULT_DB.into()));
            continue;
        }
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        let number = |v: String| match v.parse::<u64>() {
            Ok(n) if n > 0 => Ok(n),
            _ => Err(format!("not a positive number: {v}")),
        };
        match arg.as_str() {
            "-l" | "--list" => cfg.list = value()?,
            "-t" | "--threads" => cfg.threads = number(value()?)? as usize,
            "--timeout" => cfg.timeout = number(value()?)?,
            "--connect-timeout" => cfg.connect_timeout = number(value()?)?,
            "--url" => cfg.url = value()?,
            "--sort" => cfg.sort = true,
            "-w" | "--working-only" => cfg.working_only = true,
            "--export-working" => cfg.export_working = true,
            "--export-foxyproxy" => cfg.export_foxyproxy = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ => return Err(format!("unknown option: {arg}\n{USAGE}")),
        }
    }
    Ok(cfg)
}

/// Splits `protocol://address`, accepting only the protocols we can test.
fn split(proxy: &str) -> Option<(&str, &str)> {
    let (protocol, address) = proxy.split_once("://")?;
    let valid = PROTOCOLS.contains(&protocol) && !address.is_empty() && !proxy.contains(',');
    valid.then_some((protocol, address))
}

/// Returns the IP seen through the proxy, or a short reason for the failure.
fn request(proxy: &str, cfg: &Config) -> Result<(IpAddr, Duration), String> {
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

fn check(proxy: &str, cfg: &Config) -> db::Record {
    let start = Instant::now();
    let result = request(proxy, cfg);
    db::Record::new(proxy, result, start.elapsed())
}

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
fn export_foxyproxy(proxies: &[(&str, Option<IpAddr>)]) -> io::Result<()> {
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

/// --sort: only reorders what is already in the database.
fn sort(cfg: &Config) -> io::Result<()> {
    let path = cfg.db.as_deref().unwrap_or(DEFAULT_DB);
    let sorted = db::sort(path)?;
    println!(
        "{path}: {} working, {} failed",
        sorted.working.len(),
        sorted.failed
    );
    println!(
        "Sorted by response time, saved to {}",
        sorted.path.display()
    );
    let proxies: Vec<&str> = sorted.working.iter().map(|(p, _)| p.as_str()).collect();
    if cfg.export_working {
        export_working(&proxies)?;
    }
    if cfg.export_foxyproxy {
        let with_ip: Vec<_> = sorted
            .working
            .iter()
            .map(|(p, ip)| (p.as_str(), *ip))
            .collect();
        export_foxyproxy(&with_ip)?;
    }
    Ok(())
}

/// working_<protocol>.txt holds plain address lines.
fn output_name(protocol: &str) -> String {
    format!("working_{protocol}.txt")
}

/// The addresses of one protocol, in the order given.
fn addresses<'a>(proxies: &'a [&str], protocol: &'a str) -> impl Iterator<Item = &'a str> {
    proxies
        .iter()
        .filter_map(|p| split(p))
        .filter(move |(found, _)| *found == protocol)
        .map(|(_, address)| address)
}

fn export_working(proxies: &[&str]) -> io::Result<()> {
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

fn run(cfg: &Config) -> io::Result<()> {
    // Read the list first, so a wrong path does not wipe earlier results.
    let text = fs::read_to_string(&cfg.list)
        .map_err(|e| io::Error::new(e.kind(), format!("cannot read {}: {e}", cfg.list)))?;

    let mut seen = HashSet::new();
    let mut proxies = Vec::new();
    let (mut duplicates, mut invalid) = (0, 0);
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if split(line).is_none() {
            invalid += 1;
        } else if seen.insert(line) {
            proxies.push(line);
        } else {
            duplicates += 1;
        }
    }

    let mut database = match &cfg.db {
        Some(path) => Some(db::Db::open(path)?),
        None => None,
    };

    // Results known from earlier runs, then the ones from this run.
    let mut working: HashMap<&str, bool> = HashMap::new();
    let mut exits: HashMap<&str, IpAddr> = HashMap::new();
    let mut pending = Vec::new();
    for &proxy in &proxies {
        match database.as_ref().and_then(|d| d.tested.get(proxy)) {
            Some(&(ok, ip)) => {
                working.insert(proxy, ok);
                if let Some(ip) = ip {
                    exits.insert(proxy, ip);
                }
            }
            None => pending.push(proxy),
        }
    }

    println!(
        "{}: {} proxies ({duplicates} duplicates, {invalid} invalid lines skipped)",
        cfg.list,
        proxies.len()
    );
    if let Some(path) = &cfg.db {
        println!(
            "{path}: {} already tested, {} left",
            working.len(),
            pending.len()
        );
    }

    // Written as results arrive too, so an interrupted run keeps them.
    let mut outputs = HashMap::new();
    if cfg.export_working {
        let known: Vec<&str> = proxies
            .iter()
            .copied()
            .filter(|p| working.get(p) == Some(&true))
            .collect();
        for protocol in PROTOCOLS {
            let mut file = File::create(output_name(protocol))?;
            for address in addresses(&known, protocol) {
                writeln!(file, "{address}")?;
            }
            outputs.insert(protocol, file);
        }
    }

    println!("\n========== TESTING ==========");

    let total = pending.len();
    let width = total.to_string().len();
    let (green, red, reset) = if io::stdout().is_terminal() {
        ("\x1b[32m", "\x1b[31m", "\x1b[0m")
    } else {
        ("", "", "")
    };

    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();

    thread::scope(|s| -> io::Result<()> {
        for _ in 0..cfg.threads.min(total) {
            let tx = tx.clone();
            let (next, pending) = (&next, &pending);
            s.spawn(move || loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(proxy) = pending.get(i) else { break };
                if tx.send((i, check(proxy, cfg))).is_err() {
                    break;
                }
            });
        }
        drop(tx); // the loop below ends once every worker is done

        // Only this thread prints and writes, so lines never get mixed up.
        for (done, (i, record)) in rx.into_iter().enumerate() {
            let proxy = pending[i];
            // saved right away, so an interrupted run can resume
            if let Some(database) = database.as_mut() {
                database.append(&record)?;
            }
            working.insert(proxy, record.ip.is_some());

            let prefix = format!("[{:>width$}/{total}] {proxy:<31} ", done + 1);
            let ms = record.ms;
            match record.ip {
                Some(ip) => {
                    exits.insert(proxy, ip);
                    println!("{prefix}{green}WORKING{reset} {ms:>5} ms  IP: {ip}");
                    if let Some((protocol, address)) = split(proxy) {
                        if let Some(file) = outputs.get_mut(protocol) {
                            writeln!(file, "{address}")?;
                        }
                    }
                }
                None if !cfg.working_only => {
                    println!("{prefix}{red}FAILED{reset}  {}", record.error)
                }
                None => {}
            }
        }
        Ok(())
    })?;

    println!("\n========== SUMMARY ==========");
    let good: Vec<&str> = proxies
        .iter()
        .copied()
        .filter(|p| working.get(p) == Some(&true))
        .collect();
    for protocol in PROTOCOLS {
        let tested = proxies
            .iter()
            .filter(|p| split(p).is_some_and(|(found, _)| found == protocol))
            .count();
        println!(
            "{:<8}{}/{tested} working",
            format!("{}:", protocol.to_uppercase()),
            addresses(&good, protocol).count()
        );
    }

    // rewrites in the same order as the input list
    if cfg.export_working {
        export_working(&good)?;
    }
    if cfg.export_foxyproxy {
        let with_ip: Vec<_> = good.iter().map(|&p| (p, exits.get(p).copied())).collect();
        export_foxyproxy(&with_ip)?;
    }

    println!("\nAll tests completed.");
    Ok(())
}

fn main() {
    let cfg = match parse_args() {
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let result = if cfg.sort { sort(&cfg) } else { run(&cfg) };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
