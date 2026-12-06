//! Settings and constants shared by every module.

pub const DEFAULT_DB: &str = "lists/tested.csv";
pub const FOXYPROXY_FILE: &str = "foxyproxy.txt";
pub const PROTOCOLS: [&str; 4] = ["http", "https", "socks4", "socks5"];

pub const DEFAULT_LIST: &str = "lists/ips.txt";

pub struct Config {
    pub list: String,
    pub db: Option<String>,
    pub sort: bool,
    pub threads: usize,
    pub timeout: u64,
    pub connect_timeout: u64,
    pub url: String,
    pub working_only: bool,
    pub export_working: bool,
    pub export_foxyproxy: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            list: DEFAULT_LIST.into(),
            db: None,
            sort: false,
            threads: 50,
            timeout: 12,
            connect_timeout: 5,
            url: "https://api.ipify.org".into(),
            working_only: false,
            export_working: false,
            export_foxyproxy: false,
        }
    }
}
