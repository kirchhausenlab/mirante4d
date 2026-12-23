use rcgen::{CertificateParams, DnType, KeyPair, SanType};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const CERT_VALIDITY_DAYS: i64 = 365;
const CERT_RENEW_MARGIN_DAYS: i64 = 7;

pub fn is_stable_san_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_unspecified() && !v4.is_link_local() && !v4.is_multicast() && !v4.is_broadcast()
        }
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

pub fn collect_lan_ips() -> Vec<IpAddr> {
    let mut ips = Vec::new();
    if let Ok(ip) = local_ip_address::local_ip()
        && is_stable_san_ip(ip)
    {
        ips.push(ip);
    }
    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (_, ip) in ifaces {
            if !ip.is_loopback() && is_stable_san_ip(ip) && !ips.contains(&ip) {
                ips.push(ip);
            }
        }
    }
    let lo_v4 = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    if !ips.contains(&lo_v4) {
        ips.push(lo_v4);
    }
    let lo_v6 = IpAddr::V6(std::net::Ipv6Addr::LOCALHOST);
    if !ips.contains(&lo_v6) {
        ips.push(lo_v6);
    }
    ips.sort();
    ips
}

pub fn primary_lan_ip() -> IpAddr {
    primary_lan_ip_for(false)
}

pub fn primary_lan_ip_for(prefer_ipv6: bool) -> IpAddr {
    if !prefer_ipv6
        && let Ok(ip) = local_ip_address::local_ip()
        && !ip.is_loopback()
        && is_stable_san_ip(ip)
    {
        return ip;
    }
    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        if prefer_ipv6 {
            for (_, ip) in &ifaces {
                if ip.is_ipv6() && !ip.is_loopback() && is_stable_san_ip(*ip) {
                    return *ip;
                }
            }
            return IpAddr::V6(std::net::Ipv6Addr::LOCALHOST);
        }
        for (_, ip) in &ifaces {
            if ip.is_ipv4() && !ip.is_loopback() && is_stable_san_ip(*ip) {
                return *ip;
            }
        }
        for (_, ip) in ifaces {
            if ip.is_ipv6() && !ip.is_loopback() && is_stable_san_ip(ip) {
                return ip;
            }
        }
    }
    if prefer_ipv6 {
        IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
    } else {
        IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
    }
}

fn tls_cache_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("mirante4d").join("vr_tls"))
}

fn ip_signature(ips: &[IpAddr]) -> String {
    let mut parts: Vec<String> = ips.iter().map(ToString::to_string).collect();
    parts.sort();
    parts.join(",")
}

fn current_epoch_days() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86_400) as i64)
        .unwrap_or(20_000)
}

pub fn load_or_create_tls_config(ips: &[IpAddr]) -> Result<Arc<ServerConfig>, String> {
    let dir = tls_cache_dir();
    load_or_create_tls_config_in(dir.as_deref(), ips, current_epoch_days())
}

pub fn load_or_create_tls_config_in(
    cache_dir: Option<&Path>,
    ips: &[IpAddr],
    now_days: i64,
) -> Result<Arc<ServerConfig>, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let sig = ip_signature(ips);

    if let Some(dir) = cache_dir
        && let (Ok(saved_sig), Ok(exp_txt), Ok(cert_der), Ok(key_der)) = (
            std::fs::read_to_string(dir.join("ips.txt")),
            std::fs::read_to_string(dir.join("expires_day.txt")),
            std::fs::read(dir.join("cert.der")),
            std::fs::read(dir.join("key.der")),
        )
        && saved_sig.trim() == sig
        && let Ok(expires_day) = exp_txt.trim().parse::<i64>()
        && now_days + CERT_RENEW_MARGIN_DAYS < expires_day
        && expires_day <= now_days + CERT_VALIDITY_DAYS + 1
        && let Ok(cfg) = build_server_config(cert_der, key_der)
    {
        return Ok(cfg);
    }

    let expires_day = now_days + CERT_VALIDITY_DAYS;
    let mut params = CertificateParams::default();
    let (y0, m0, d0) = civil_from_days(now_days - 1);
    let (y1, m1, d1) = civil_from_days(expires_day);
    params.not_before = rcgen::date_time_ymd(y0, m0, d0);
    params.not_after = rcgen::date_time_ymd(y1, m1, d1);
    params
        .distinguished_name
        .push(DnType::CommonName, "Mirante4D VR Host");
    params.subject_alt_names.clear();
    if let Ok(dns) = rcgen::Ia5String::try_from("localhost") {
        params.subject_alt_names.push(SanType::DnsName(dns));
    }
    for &ip in ips {
        params.subject_alt_names.push(SanType::IpAddress(ip));
    }
    let key_pair = KeyPair::generate().map_err(|e| format!("TLS keygen failed: {e}"))?;
    let cert = params
        .self_signed(&key_pair)
        .map_err(|e| format!("TLS self-sign failed: {e}"))?;
    let cert_der = cert.der().to_vec();
    let key_der = key_pair.serialize_der();

    if let Some(dir) = cache_dir
        && std::fs::create_dir_all(dir).is_ok()
    {
        set_dir_owner_only(dir);
        let _ = std::fs::write(dir.join("cert.der"), &cert_der);
        let _ = write_owner_only(&dir.join("key.der"), &key_der);
        let _ = std::fs::write(dir.join("ips.txt"), &sig);
        let _ = std::fs::write(dir.join("expires_day.txt"), expires_day.to_string());
    }

    build_server_config(cert_der, key_der)
}

#[cfg(unix)]
fn set_dir_owner_only(dir: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn set_dir_owner_only(_dir: &std::path::Path) {}

#[cfg(unix)]
fn write_owner_only(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(data)?;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    Ok(())
}

#[cfg(not(unix))]
fn write_owner_only(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, data)
}

fn build_server_config(cert_der: Vec<u8>, key_der: Vec<u8>) -> Result<Arc<ServerConfig>, String> {
    let cert_chain = vec![CertificateDer::from(cert_der)];
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der));
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(cert_chain, key)
        .map_err(|e| format!("rustls config failed: {e}"))?;
    Ok(Arc::new(config))
}

fn civil_from_days(days_since_epoch: i64) -> (i32, u8, u8) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u8, d as u8)
}
