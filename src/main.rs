//! Multithreaded HTTP / HTTPS / SOCKS4 / SOCKS5 proxy tester.

mod cli;
mod config;
mod files;
mod geo;
mod request;
mod util;

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, IsTerminal, Write};
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use config::{Config, DEFAULT_DB, PROTOCOLS};
use files::{List, export_foxyproxy, export_working, output_name, read_list};
use request::{check, port_open};
use util::{addresses, split};

/// Proxies handled by one thread, one after another.
struct Job<'a> {
    /// set for lines without a protocol: check this port first
    precheck: Option<&'a str>,
    proxies: Vec<&'a str>,
}

/// --sort: only reorders what is already in the database.
fn sort(cfg: &Config) -> io::Result<()> {
    let path = cfg.db.as_deref().unwrap_or(DEFAULT_DB);
    let sorted = util::sort(path)?;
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

fn run(cfg: &Config) -> io::Result<()> {
    let List {
        proxies: listed,
        bare,
        duplicates,
        invalid,
    } = read_list(&cfg.list)?;
    let proxies: Vec<&str> = listed.iter().map(String::as_str).collect();

    let mut database = match &cfg.db {
        Some(path) => Some(files::Db::open(path)?),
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
        "{}: {} proxies to check ({duplicates} duplicate, {invalid} invalid lines skipped)",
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

    // The protocols of an address without one share a job.
    let mut jobs: Vec<Job> = Vec::new();
    let mut job_of = HashMap::new();
    for &proxy in &pending {
        match split(proxy).filter(|(_, address)| bare.contains(*address)) {
            Some((_, address)) => {
                let i = *job_of.entry(address).or_insert_with(|| {
                    jobs.push(Job {
                        precheck: Some(address),
                        proxies: Vec::new(),
                    });
                    jobs.len() - 1
                });
                jobs[i].proxies.push(proxy);
            }
            None => jobs.push(Job {
                precheck: None,
                proxies: vec![proxy],
            }),
        }
    }

    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();

    thread::scope(|s| -> io::Result<()> {
        for _ in 0..cfg.threads.min(jobs.len()) {
            let tx = tx.clone();
            let (next, jobs) = (&next, &jobs);
            s.spawn(move || {
                while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if job.precheck.is_some_and(|address| !port_open(address, cfg)) {
                        // one message fails all of them at once
                        let timeout = Duration::from_secs(cfg.connect_timeout);
                        let closed = job.proxies.iter().map(|&proxy| {
                            let record = files::Record::new(proxy, Err("closed".into()), timeout);
                            (proxy, record)
                        });
                        if tx.send(closed.collect::<Vec<_>>()).is_err() {
                            break;
                        }
                        continue;
                    }
                    for &proxy in &job.proxies {
                        // sent one by one, so each result is saved right away
                        if tx.send(vec![(proxy, check(proxy, cfg))]).is_err() {
                            return;
                        }
                    }
                }
            });
        }
        drop(tx); // the loop below ends once every worker is done

        // Only this thread prints and writes, so lines never get mixed up.
        let mut done = 0;
        for results in rx {
            done += results.len();
            // saved right away, so an interrupted run can resume
            for (proxy, record) in &results {
                if let Some(database) = database.as_mut() {
                    database.append(record)?;
                }
                working.insert(proxy, record.ip.is_some());
            }

            // several results at once means the port was closed
            let (proxy, record) = &results[0];
            let name = match split(proxy) {
                Some((_, address)) if results.len() > 1 => address,
                _ => proxy,
            };
            let prefix = format!("[{done:>width$}/{total}] {name:<31} ");
            let ms = record.ms;
            match record.ip {
                Some(ip) => {
                    exits.insert(proxy, ip);
                    println!("{prefix}{green}WORKING{reset} {ms:>5} ms  IP: {ip}");
                    if let Some((protocol, address)) = split(proxy)
                        && let Some(file) = outputs.get_mut(protocol)
                    {
                        writeln!(file, "{address}")?;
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
    let cfg = match cli::parse_args() {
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
