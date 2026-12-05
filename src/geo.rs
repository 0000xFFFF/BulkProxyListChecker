//! Offline IP to country lookup, for FoxyProxy flags.

use std::net::IpAddr;
use std::path::Path;

use maxminddb::{geoip2, Reader};

/// DB-IP "IP to Country Lite" (CC BY 4.0, https://db-ip.com), downloaded by the user.
pub const GEO_FILE: &str = "lists/dbip-country.mmdb";

pub struct Geo(Reader<Vec<u8>>);

impl Geo {
    /// Returns None, with a note, if the file is missing or unreadable.
    pub fn open() -> Option<Geo> {
        if !Path::new(GEO_FILE).exists() {
            println!("No {GEO_FILE}: exporting without country flags (see README)");
            return None;
        }
        match Reader::open_readfile(GEO_FILE) {
            Ok(reader) => Some(Geo(reader)),
            Err(e) => {
                println!("Cannot read {GEO_FILE}, exporting without country flags: {e}");
                None
            }
        }
    }

    /// FoxyProxy query parameters for the country of this IP, if known.
    pub fn params(&self, ip: IpAddr) -> Option<String> {
        let found: geoip2::Country = self.0.lookup(ip).ok()?.decode().ok()??;
        let code = found.country.iso_code?;
        // ZZ marks addresses that belong to no country
        if code == "ZZ" {
            return None;
        }
        let mut params = format!("&cc={}", encode(code));
        if let Some(name) = found.country.names.english {
            params.push_str(&format!("&country={}", encode(name)));
        }
        Some(params)
    }
}

/// Percent-encoding for a URL query value.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}
