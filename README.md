# bplc

A multithreaded tester for HTTP, HTTPS, SOCKS4 and SOCKS5 proxies, with
[FoxyProxy](https://github.com/foxyproxy/firefox-extension/wiki/Import-Proxy-List) list export.

## What it does

- Reads proxies from `lists/ips.txt` and skips duplicates and invalid lines.
- Finds out which protocols each `ip:port` speaks, if the list does not say.
- Sends a request through each proxy (50 at a time by default).
- Prints whether each one works, its response time and its exit IP.
- Optionally records results in a CSV, so a later run skips proxies already tested.
- Exports working proxies as plain lists or for FoxyProxy.

## Add your proxies

Put them in `lists/ips.txt`, one per line, as `ip:port`:

```text
203.0.113.10:8080
203.0.113.11:1080
# lines starting with # are ignored
```

Each address is tried as `http`, `https`, `socks4` and `socks5`, and more than
one may work. If nothing accepts a connection on the port, all four are marked
failed (`closed`) without being tried.

If you know the protocol, write `protocol://ip:port` to test only that one:

```text
socks5://203.0.113.13:1080
```

The protocol must be one of `http`, `https`, `socks4` or `socks5`, in lowercase.
`https` means the connection to the proxy itself uses TLS. A proxy that only
tunnels HTTPS sites is usually an `http` proxy.

## Build and run

You need [Rust](https://rustup.rs). Run these from the project folder:

```bash
cargo run --release
```

Options go after `--`.

## Options

```console
Usage: bplc [options]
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
  -h, --help               show this help
```

Output looks like this:

```text
[1/3] socks5://203.0.113.13:1080      WORKING   412 ms  IP: 203.0.113.13
[2/3] http://203.0.113.10:8080        FAILED  connect
[3/3] socks4://203.0.113.12:1080      FAILED  timeout
```

Results are only saved if you use `--db`, `--export-working` or `--export-foxyproxy`.

## The database

`--db` writes one row per proxy as soon as it has been tested:

```text
proxy,status,response_ms,exit_ip,same_ip,error,tested_at
```

- `same_ip`: whether the exit IP matches the proxy's address.
- `error`: why it failed (`timeout`, `connect`, `request`, `http_<code>`, `bad_reply`, `bad_proxy`, `closed`).
- `tested_at`: time in UTC.

Both working and failed proxies are skipped on later runs. To test everything
again, delete or rename the CSV.

`--sort` leaves the database unchanged and writes a copy such as
`lists/tested_sorted.csv`: working proxies first, quickest on top. Without
`--db` it reads `lists/tested.csv`.

## Import into FoxyProxy

1. Run with `--export-foxyproxy`.
2. Open FoxyProxy's options and find **Import Proxy List**.
3. Paste the contents of `foxyproxy.txt`, import and save.

### Country flags (optional)

The export can add each proxy's country, which FoxyProxy shows as a flag. The
lookup is offline: nothing is sent to a geolocation API.

1. Download the free **IP to Country Lite** database in MMDB format from
   [DB-IP](https://db-ip.com/db/download/ip-to-country-lite) (about 8 MB).
2. Unzip it and save it as `lists/dbip-country.mmdb`.
3. Export as usual. Already tested proxies don't need testing again:

   ```bash
   cargo run --release -- --db --sort --export-foxyproxy
   ```

The country is that of the exit IP, and free data can be wrong for some
addresses. Without the file, the export has no flags. The database is updated
monthly.

[IP Geolocation by DB-IP](https://db-ip.com), licensed under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

## Proxy list sources

- https://justfreeproxies.com/socks5-proxy-list

Free public proxies are run by strangers and often stop working. Don't send
passwords or other private data through them.
