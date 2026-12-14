//! OpenVPN profile (.ovpn) inspection shared by the app and the Windows service.
//!
//! The tunnel runs the OpenVPN 3 core, which never runs scripts. Still, a profile crosses a
//! privilege boundary (on Windows it reaches a SYSTEM service), so:
//! - directives that run programs or write local files are removed at import (`sanitize`)
//!   and rejected afterwards (`validate`);
//! - every key/certificate must be inline (`<ca>...</ca>`): file paths are never followed.

/// Protocol name of OpenVPN profiles (alongside the openconnect protocols)
pub const PROTOCOL: &str = "openvpn";
/// Upper bound of a profile (OpenVPN 3 itself allows 256 KiB)
pub const MAX_PROFILE_BYTES: usize = 256 * 1024;

/// Directives that run local programs, write local files or change the local machine.
/// They have no meaning in VPN Hub (routes/DNS are applied by the app).
const LOCAL_DIRECTIVES: &[&str] = &[
    "up",
    "down",
    "route-up",
    "route-pre-down",
    "ipchange",
    "tls-verify",
    "plugin",
    "learn-address",
    "auth-user-pass-verify",
    "client-connect",
    "client-disconnect",
    "script-security",
    "up-delay",
    "down-pre",
    "up-restart",
    "management",
    "management-client",
    "management-query-passwords",
    "management-hold",
    "management-signal",
    "management-forget-disconnect",
    "management-up-down",
    "management-client-auth",
    "management-external-key",
    "management-external-cert",
    "log",
    "log-append",
    "status",
    "status-version",
    "writepid",
    "daemon",
    "user",
    "group",
    "chroot",
    "cd",
    "config",
    "tmp-dir",
    "dev-node",
    "service",
    "setenv-safe",
    "machine-readable-output",
    "syslog",
];

/// Directives whose argument is a file unless the value is given inline (`[inline]` or a
/// `<name>` block)
const FILE_DIRECTIVES: &[&str] = &[
    "ca",
    "cert",
    "key",
    "extra-certs",
    "tls-auth",
    "tls-crypt",
    "tls-crypt-v2",
    "pkcs12",
    "secret",
    "dh",
    "crl-verify",
    "http-proxy-user-pass",
    "askpass",
    "auth-user-pass",
    "capath",
];

/// What the app needs to know about a profile
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Summary {
    /// First `remote` host (for display)
    pub remote: String,
    /// `auth-user-pass`: username/password required
    pub auth_user_pass: bool,
    /// `static-challenge "text" echo`: asked together with the password (often an OTP)
    pub static_challenge: Option<String>,
    pub static_challenge_echo: bool,
    /// The inline private key is encrypted
    pub key_password_required: bool,
}

/// Result of `sanitize`: cleaned profile text plus the directives that were removed
#[derive(Debug, Clone)]
pub struct Sanitized {
    pub text: String,
    pub summary: Summary,
    pub removed: Vec<String>,
}

struct Line<'a> {
    raw: &'a str,
    /// Directive and arguments; None for comments, blank lines and inline block contents
    tokens: Option<Vec<String>>,
}

/// Splits a directive line into tokens (quotes and backslash escapes as in OpenVPN)
fn tokenize(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                in_token = true;
            }
            (None, '\\') => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                    in_token = true;
                }
            }
            (None, c) if c.is_whitespace() => {
                if in_token {
                    out.push(std::mem::take(&mut cur));
                    in_token = false;
                }
            }
            (None, '#' | ';') if !in_token => break,
            (None, c) => {
                cur.push(c);
                in_token = true;
            }
        }
    }
    if in_token {
        out.push(cur);
    }
    out
}

/// Inline block start (`<ca>`) or end (`</ca>`)
fn block_tag(line: &str) -> Option<(bool, String)> {
    let t = line.trim();
    let inner = t.strip_prefix('<')?.strip_suffix('>')?;
    let (closing, name) = match inner.strip_prefix('/') {
        Some(n) => (true, n),
        None => (false, inner),
    };
    let ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then(|| (closing, name.to_ascii_lowercase()))
}

struct Parsed<'a> {
    lines: Vec<Line<'a>>,
    /// Inline blocks with their contents
    blocks: Vec<(String, String)>,
}

fn parse(text: &str) -> Result<Parsed<'_>, String> {
    if text.len() > MAX_PROFILE_BYTES {
        return Err(format!("Profil çok büyük (en fazla {} KB)", MAX_PROFILE_BYTES / 1024));
    }
    if text.contains('\0') {
        return Err("Profil geçerli bir metin dosyası değil".into());
    }
    let mut lines = Vec::new();
    let mut blocks = Vec::new();
    let mut open: Option<(String, String)> = None;
    for raw in text.lines() {
        if let Some((name, body)) = open.as_mut() {
            if block_tag(raw) == Some((true, name.clone())) {
                blocks.push(open.take().expect("open block"));
            } else {
                body.push_str(raw);
                body.push('\n');
            }
            lines.push(Line { raw, tokens: None });
            continue;
        }
        match block_tag(raw) {
            Some((false, name)) => {
                open = Some((name, String::new()));
                lines.push(Line { raw, tokens: None });
            }
            Some((true, name)) => return Err(format!("Profilde eşi olmayan </{name}> var")),
            None => {
                let mut tokens = tokenize(raw);
                if let Some(first) = tokens.first_mut() {
                    // Command-line form is accepted in profiles too: "--remote"
                    *first = first.trim_start_matches("--").to_ascii_lowercase();
                }
                lines.push(Line { raw, tokens: (!tokens.is_empty()).then_some(tokens) });
            }
        }
    }
    if let Some((name, _)) = open {
        return Err(format!("Profilde <{name}> bloğu kapanmamış"));
    }
    Ok(Parsed { lines, blocks })
}

fn summarize(p: &Parsed) -> Result<Summary, String> {
    let mut s = Summary::default();
    let mut missing_files = Vec::new();
    let has_block = |name: &str| p.blocks.iter().any(|(n, _)| n == name);
    for tokens in p.lines.iter().filter_map(|l| l.tokens.as_ref()) {
        let name = tokens[0].as_str();
        match name {
            "remote" if s.remote.is_empty() => s.remote = tokens.get(1).cloned().unwrap_or_default(),
            "auth-user-pass" => s.auth_user_pass = true,
            "static-challenge" => {
                s.static_challenge = Some(tokens.get(1).cloned().unwrap_or_default());
                s.static_challenge_echo = tokens.get(2).is_some_and(|e| e == "1");
            }
            "dev" if tokens.get(1).is_some_and(|d| d.starts_with("tap")) => {
                return Err("TAP (katman 2) profilleri desteklenmiyor; sadece 'dev tun'".into());
            }
            _ => {}
        }
        if FILE_DIRECTIVES.contains(&name) {
            match tokens.get(1).map(String::as_str) {
                // auth-user-pass/askpass without argument: asked interactively
                None if matches!(name, "auth-user-pass" | "askpass") => {}
                None | Some("[inline]") if has_block(name) => {}
                None => missing_files.push(name.to_string()),
                Some("[inline]") => missing_files.push(name.to_string()),
                Some(_) => missing_files.push(name.to_string()),
            }
        }
    }
    // Inline credentials (<auth-user-pass>) are not supported: they would bypass the Keychain
    if has_block("auth-user-pass") {
        return Err("Profilde gömülü kullanıcı adı/şifre var (<auth-user-pass>); kaldırıp şifreyi VPN Hub'a girin".into());
    }
    if !missing_files.is_empty() {
        missing_files.sort();
        missing_files.dedup();
        return Err(format!(
            "Profil dışarıdaki dosyalara başvuruyor ({}). Sertifika ve anahtarları profile gömün (<ca>...</ca> gibi) ya da sağlayıcının tek dosyalık .ovpn profilini kullanın.",
            missing_files.join(", ")
        ));
    }
    if s.remote.is_empty() {
        return Err("Profilde sunucu (remote) yok".into());
    }
    s.key_password_required = p
        .blocks
        .iter()
        .any(|(n, body)| n == "key" && (body.contains("ENCRYPTED") || body.contains("Proc-Type: 4,ENCRYPTED")));
    Ok(s)
}

/// Import: removes local directives and checks the rest
pub fn sanitize(text: &str) -> Result<Sanitized, String> {
    let parsed = parse(text)?;
    let mut removed = Vec::new();
    let mut out = String::with_capacity(text.len());
    for line in &parsed.lines {
        if let Some(tokens) = &line.tokens {
            let name = tokens[0].as_str();
            // auth-user-pass with a file: keep the directive, drop the file
            if name == "auth-user-pass" && tokens.len() > 1 {
                removed.push(format!("{name} {}", tokens[1]));
                out.push_str("auth-user-pass\n");
                continue;
            }
            if LOCAL_DIRECTIVES.contains(&name) {
                removed.push(name.to_string());
                continue;
            }
        }
        out.push_str(line.raw.trim_end_matches('\r'));
        out.push('\n');
    }
    let summary = summarize(&parse(&out)?)?;
    removed.dedup();
    Ok(Sanitized { text: out, summary, removed })
}

/// Connect time (app and Windows service): the profile must already be clean
pub fn validate(text: &str) -> Result<Summary, String> {
    let parsed = parse(text)?;
    if let Some(name) = parsed
        .lines
        .iter()
        .filter_map(|l| l.tokens.as_ref())
        .map(|t| t[0].as_str())
        .find(|n| LOCAL_DIRECTIVES.contains(n))
    {
        return Err(format!("Profilde izin verilmeyen satır var: {name}"));
    }
    summarize(&parsed)
}

/// `CRV1:<flags>:<state>:<base64 user>:<text>` dynamic challenge from the server
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicChallenge {
    pub text: String,
    pub echo: bool,
}

pub fn parse_dynamic_challenge(cookie: &str) -> Option<DynamicChallenge> {
    let rest = cookie.strip_prefix("CRV1:")?;
    let mut parts = rest.splitn(4, ':');
    let flags = parts.next()?;
    let _state = parts.next()?;
    let _user = parts.next()?;
    let text = parts.next()?.to_string();
    Some(DynamicChallenge { text, echo: flags.split(',').any(|f| f == "E") })
}

/// Settings the OpenVPN 3 core received from the server (ovpnglue `establish` JSON).
/// Windows: vpnhub-ovpn.exe adds `tun_index`, the Wintun interface to configure.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct PushedSettings {
    #[serde(default)]
    pub tun_index: u32,
    #[serde(default)]
    pub remote: String,
    #[serde(default)]
    pub addresses: Vec<PushedPrefix>,
    #[serde(default)]
    pub reroute_ipv4: bool,
    #[serde(default)]
    pub routes: Vec<PushedPrefix>,
    #[serde(default)]
    pub excluded_routes: Vec<PushedPrefix>,
    #[serde(default)]
    pub dns_servers: Vec<String>,
    #[serde(default)]
    pub search_domains: Vec<String>,
    #[serde(default)]
    pub split_domains: Vec<String>,
    #[serde(default)]
    pub mtu: u32,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct PushedPrefix {
    pub address: String,
    pub prefix: u8,
    #[serde(default)]
    pub ipv6: bool,
}

/// Interface name of the Wintun adapter (vpnhub-ovpn.exe and openconnect use the same)
pub const WINDOWS_TUNDEV: &str = "VPNHub";

fn ipv4_prefix(p: &PushedPrefix) -> Option<(std::net::Ipv4Addr, u8)> {
    let addr: std::net::Ipv4Addr = p.address.parse().ok()?;
    (!p.ipv6 && p.prefix <= 32).then_some((addr, p.prefix))
}

fn mask(len: u8) -> std::net::Ipv4Addr {
    std::net::Ipv4Addr::from(if len == 0 { 0 } else { u32::MAX << (32 - len) })
}

fn network(addr: std::net::Ipv4Addr, len: u8) -> std::net::Ipv4Addr {
    std::net::Ipv4Addr::from(u32::from(addr) & u32::from(mask(len)))
}

/// Builds the vpnc-script environment (the variables openconnect would set) from the pushed
/// settings. Every value comes from the VPN server and ends up in netsh command lines, so only
/// parsed addresses and validated domain names pass. IPv4 only, as with openconnect on Windows.
/// `user_routes`/`user_domains` (the profile's split tunnel) are applied later by the wrapper.
pub fn vpnc_env(s: &PushedSettings) -> Result<std::collections::BTreeMap<String, String>, String> {
    use std::collections::BTreeMap;
    let mut env = BTreeMap::new();
    let (addr, len) = s
        .addresses
        .iter()
        .find_map(ipv4_prefix)
        .ok_or("Sunucu IPv4 tünel adresi göndermedi")?;
    let gateway: std::net::IpAddr = s.remote.parse().map_err(|_| "Sunucu adresi geçersiz")?;
    let set = |env: &mut BTreeMap<String, String>, k: &str, v: String| {
        env.insert(k.to_string(), v);
    };
    set(&mut env, "reason", "connect".into());
    set(&mut env, "TUNDEV", WINDOWS_TUNDEV.into());
    set(&mut env, "TUNIDX", s.tun_index.to_string());
    set(&mut env, "VPNGATEWAY", gateway.to_string());
    set(&mut env, "INTERNAL_IP4_ADDRESS", addr.to_string());
    set(&mut env, "INTERNAL_IP4_NETMASK", mask(len).to_string());
    set(&mut env, "INTERNAL_IP4_NETMASKLEN", len.to_string());
    set(&mut env, "INTERNAL_IP4_NETADDR", network(addr, len).to_string());
    if (576..=65535).contains(&s.mtu) {
        set(&mut env, "INTERNAL_IP4_MTU", s.mtu.to_string());
    }
    let dns: Vec<String> = s
        .dns_servers
        .iter()
        .filter_map(|d| d.parse::<std::net::Ipv4Addr>().ok())
        .map(|d| d.to_string())
        .collect();
    if !dns.is_empty() {
        set(&mut env, "INTERNAL_IP4_DNS", dns.join(" "));
    }
    let domains: Vec<String> = s
        .search_domains
        .iter()
        .map(|d| d.trim_end_matches('.').to_ascii_lowercase())
        .filter(|d| crate::validate_domain(d).is_ok())
        .collect();
    if !domains.is_empty() {
        set(&mut env, "CISCO_DEF_DOMAIN", domains.join(" "));
    }
    // Split DNS pushed by the server: only these names go to the VPN DNS (NRPT, via the wrapper)
    let split: Vec<String> = s
        .split_domains
        .iter()
        .map(|d| d.trim_end_matches('.').to_ascii_lowercase())
        .filter(|d| crate::validate_domain(d).is_ok())
        .take(crate::MAX_DNS_DOMAINS)
        .collect();
    if !split.is_empty() {
        set(&mut env, "VPNHUB_DNS_DOMAINS", split.join(","));
    }

    let mut add_list = |prefix: &str, list: &[PushedPrefix]| {
        let routes: Vec<(std::net::Ipv4Addr, u8)> =
            list.iter().filter_map(ipv4_prefix).map(|(a, l)| (network(a, l), l)).take(256).collect();
        if routes.is_empty() {
            return;
        }
        env.insert(prefix.to_string(), routes.len().to_string());
        for (i, (a, l)) in routes.iter().enumerate() {
            env.insert(format!("{prefix}_{i}_ADDR"), a.to_string());
            env.insert(format!("{prefix}_{i}_MASK"), mask(*l).to_string());
            env.insert(format!("{prefix}_{i}_MASKLEN"), l.to_string());
            env.insert(format!("{prefix}_{i}_PROTOCOL"), "0".into());
            env.insert(format!("{prefix}_{i}_SPORT"), "0".into());
            env.insert(format!("{prefix}_{i}_DPORT"), "0".into());
        }
    };
    // redirect-gateway: no split list, vpnc-script routes everything through the tunnel
    if !s.reroute_ipv4 {
        add_list("CISCO_SPLIT_INC", &s.routes);
    }
    add_list("CISCO_SPLIT_EXC", &s.excluded_routes);
    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INLINE: &str = "client\ndev tun\nproto udp\nremote vpn.example.com 1194\nauth-user-pass\n<ca>\n-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----\n</ca>\n";

    #[test]
    fn inline_profile_is_accepted() {
        let s = validate(INLINE).unwrap();
        assert_eq!(s.remote, "vpn.example.com");
        assert!(s.auth_user_pass);
        assert!(s.static_challenge.is_none());
    }

    #[test]
    fn file_references_are_rejected() {
        let p = "client\nremote a.example.com\nca /etc/ca.crt\n";
        assert!(validate(p).unwrap_err().contains("ca"));
        let p = "client\nremote a.example.com\ntls-auth ta.key 1\n";
        assert!(validate(p).is_err());
    }

    #[test]
    fn local_directives_are_removed_on_import_and_rejected_later() {
        let p = format!("{INLINE}script-security 2\nup /etc/openvpn/update-resolv-conf\nuser nobody\n");
        assert!(validate(&p).is_err());
        let s = sanitize(&p).unwrap();
        assert!(validate(&s.text).is_ok());
        assert!(s.removed.contains(&"up".to_string()));
        assert!(!s.text.contains("update-resolv-conf"));
    }

    #[test]
    fn auth_user_pass_file_is_dropped() {
        let p = INLINE.replace("auth-user-pass\n", "auth-user-pass creds.txt\n");
        assert!(validate(&p).is_err());
        let s = sanitize(&p).unwrap();
        assert!(s.summary.auth_user_pass);
        assert!(!s.text.contains("creds.txt"));
    }

    #[test]
    fn static_challenge_is_read() {
        let p = format!("{INLINE}static-challenge \"Enter OTP code\" 1\n");
        let s = validate(&p).unwrap();
        assert_eq!(s.static_challenge.as_deref(), Some("Enter OTP code"));
        assert!(s.static_challenge_echo);
    }

    #[test]
    fn unclosed_block_and_tap_are_rejected() {
        assert!(validate("remote a\n<ca>\nx\n").is_err());
        assert!(validate("remote a\ndev tap\n").is_err());
    }

    #[test]
    fn vpnc_env_from_pushed_settings() {
        let s: PushedSettings = serde_json::from_str(
            r#"{"tun_index":7,"remote":"203.0.113.5","addresses":[{"address":"10.8.0.6","prefix":24,"ipv6":false}],
            "reroute_ipv4":false,"routes":[{"address":"10.99.1.0","prefix":16,"ipv6":false},{"address":"bogus","prefix":8,"ipv6":false}],
            "excluded_routes":[],"dns_servers":["10.8.0.1","x; rm"],"search_domains":["Corp.Test","bad domain"],"split_domains":[],"mtu":1500}"#,
        )
        .unwrap();
        let env = vpnc_env(&s).unwrap();
        assert_eq!(env["TUNIDX"], "7");
        assert_eq!(env["INTERNAL_IP4_NETMASK"], "255.255.255.0");
        assert_eq!(env["INTERNAL_IP4_DNS"], "10.8.0.1");
        assert_eq!(env["CISCO_DEF_DOMAIN"], "corp.test");
        assert_eq!(env["CISCO_SPLIT_INC"], "1");
        assert_eq!(env["CISCO_SPLIT_INC_0_ADDR"], "10.99.0.0");
        let full = PushedSettings { reroute_ipv4: true, ..s };
        assert!(!vpnc_env(&full).unwrap().contains_key("CISCO_SPLIT_INC"));
    }

    #[test]
    fn dynamic_challenge_parsing() {
        let c = parse_dynamic_challenge("CRV1:R,E:Om01u7Fh4LrGBS7uh0SWmzwabUiGiW6l:Y3Ix:Please enter token PIN").unwrap();
        assert_eq!(c.text, "Please enter token PIN");
        assert!(c.echo);
        assert!(parse_dynamic_challenge("nope").is_none());
    }
}
