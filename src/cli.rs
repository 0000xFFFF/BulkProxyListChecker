//! Command line arguments.

use crate::config::{Config, DEFAULT_DB};

const USAGE: &str = "Usage: bplc [options]
  -l, --list FILE          ip:port or protocol://ip:port per line (default: lists/ips.txt)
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

pub fn parse_args() -> Result<Config, String> {
    let mut cfg = Config::default();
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
