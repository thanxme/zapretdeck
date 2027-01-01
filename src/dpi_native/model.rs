//! Public configuration and result model of the native DPI engine.
//!
//! The checks, thresholds and status names mirror Runnin4ik/dpi-detector
//! 4.2.4 (MIT) so that the native engine and the official module produce
//! equivalent results.
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct NativeConfig {
    pub tests: Vec<u8>,
    pub domains: Vec<String>,
    pub concurrency: usize,
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub ipv6: bool,
    pub proxy: Option<String>,
    pub verbose: bool,
}

impl Default for NativeConfig {
    fn default() -> Self {
        NativeConfig {
            tests: vec![0, 1, 2, 3],
            domains: Vec::new(),
            concurrency: 50,
            connect_timeout: Duration::from_secs(8),
            read_timeout: Duration::from_secs(8),
            ipv6: false,
            proxy: None,
            verbose: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StageCode {
    NetInfo,
    DnsUdp,
    DnsDoh,
    DnsDot,
    DnsHijack,
    DomainsResolve,
    DomainsTls13,
    DomainsTls12,
    DomainsHttp,
    Tcp16,
    Sni { asn: String, ip: String },
    Telegram,
}

impl StageCode {
    /// Check number (0..=5) used for weighted progress.
    pub fn test_id(&self) -> u8 {
        match self {
            StageCode::NetInfo => 0,
            StageCode::DnsUdp
            | StageCode::DnsDoh
            | StageCode::DnsDot
            | StageCode::DnsHijack => 1,
            StageCode::DomainsResolve
            | StageCode::DomainsTls13
            | StageCode::DomainsTls12
            | StageCode::DomainsHttp => 2,
            StageCode::Tcp16 => 3,
            StageCode::Sni { .. } => 4,
            StageCode::Telegram => 5,
        }
    }
}

#[derive(Clone, Debug)]
pub enum NativeEvent {
    Verbose {
        concurrency: usize,
        connect_timeout: Duration,
        read_timeout: Duration,
        ipv6: bool,
        proxy: Option<String>,
    },
    Ipv4(Option<String>),
    Ipv6(Option<String>),
    SystemDns(Vec<String>),
    Bypass(Vec<String>),
    DnsSummary {
        udp_ok: usize,
        udp_total: usize,
        doh_ok: usize,
        doh_total: usize,
        dot_ok: usize,
        dot_total: usize,
    },
    DnsHijack(String),
    DomainsSummary {
        total: usize,
        http_ok: usize,
        tls12_ok: usize,
        tls13_ok: usize,
        blocked: usize,
    },
    DomainRow {
        domain: String,
        ip: String,
        http: String,
        tls12: String,
        tls13: String,
    },
    TcpSummary {
        ok: usize,
        total: usize,
        blocked: usize,
        mixed: usize,
        elapsed_ms: u64,
    },
    TcpRow {
        id: String,
        asn: String,
        provider: String,
        ip: String,
        status: String,
        detail: String,
    },
    SniRow {
        asn: String,
        ip: String,
        found: Vec<String>,
        ban: bool,
        detail: String,
    },
    TelegramDc {
        ok: usize,
        total: usize,
    },
    TelegramSummary {
        verdict: String,
        dc_ok: usize,
        dc_total: usize,
        download_status: String,
        download_mb: f64,
        upload_status: String,
        upload_mb: f64,
    },
}

#[derive(Clone, Debug)]
pub enum NativeUpdate {
    Stage(StageCode),
    Progress {
        test: u8,
        done: usize,
        total: usize,
        label: String,
    },
    Line(NativeEvent),
}

#[derive(Clone, Debug, Default)]
pub struct NativeReport {
    pub net: Option<NetInfo>,
    pub dns: Option<DnsSummary>,
    pub domains: Option<DomainsSummary>,
    pub tcp16: Option<Tcp16Summary>,
    pub sni: Option<SniSummary>,
    pub telegram: Option<TelegramSummary>,
    pub cancelled: bool,
}

// ===================== Network / system (test 0) =====================

#[derive(Clone, Debug, Default)]
pub struct IpInfo {
    pub ip: Option<String>,
    pub ttlb_ms: Option<u32>,
    pub timed_out: bool,
    pub asn: Option<String>,
    pub subnet: Option<String>,
    pub cc: Option<String>,
    pub org: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SystemDns {
    pub os: Option<String>,
    pub active: Vec<(String, String)>, // (server, "static" | "dhcp")
    pub active_name: Option<String>,
    pub active_ip: Option<String>,
    pub other_static: Vec<(String, String)>, // (server, adapter name)
    pub doh: Vec<String>,                    // servers with Windows DoH enabled
    pub upstream: Option<String>,
    pub upstream_label: Option<String>,
    pub fallback: bool,
}

#[derive(Clone, Debug, Default)]
pub struct NetInfo {
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub dns: Vec<String>,
    pub bypass: Vec<String>,
    pub v4: Option<IpInfo>,
    pub v6: Option<IpInfo>,
    pub system: SystemDns,
    pub no_public_ip: bool,
}

// ===================== DNS (test 1) =====================

#[derive(Clone, Debug, Default)]
pub struct DnsCell {
    pub text: String,
    /// ok | warn | err | fakeip | muted
    pub kind: String,
}

#[derive(Clone, Debug, Default)]
pub struct DnsProviderRow {
    pub name: String,
    pub doh: Vec<DnsCell>,
    pub dot: Vec<DnsCell>,
    pub udp: Vec<DnsCell>,
    pub egress: Vec<DnsCell>,
    pub subst: Vec<DnsCell>,
}

#[derive(Clone, Debug, Default)]
pub struct DnsSummary {
    pub udp_ok: usize,
    pub udp_total: usize,
    pub doh_ok: usize,
    pub doh_total: usize,
    pub dot_ok: usize,
    pub dot_total: usize,
    /// Human-readable resolver hijack messages (brand names).
    pub hijack: Vec<String>,
    pub hijacked_brands: Vec<String>,
    pub resolvers_total: usize,
    pub subst_sub: usize,
    pub subst_total: usize,
    pub fakeip_sub: usize,
    pub fakeip_total: usize,
    pub providers: Vec<DnsProviderRow>,
    pub forbidden: Vec<String>,
    pub allowed: Vec<String>,
    pub top_stub: Option<String>,
    pub top_stub_fakeip: bool,
}

// ===================== Domains (test 2) =====================

#[derive(Clone, Debug, Default)]
pub struct DomainRow {
    pub domain: String,
    pub ip: String,
    pub http: String,
    pub tls12: String,
    pub tls13: String,
    /// ok | warn | err | muted | fake
    pub http_kind: String,
    pub tls12_kind: String,
    pub tls13_kind: String,
    pub detail: String,
    pub http_detail: String,
    pub tls12_detail: String,
    pub tls13_detail: String,
    pub resolved_ip: Option<String>,
    /// None — DNS FAIL, Some(true) — fake/stub, Some(false) — clean.
    pub dns_fake: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct DomainsSummary {
    pub total: usize,
    pub http_ok: usize,
    pub tls12_ok: usize,
    pub tls13_ok: usize,
    pub blocked: usize,
    pub ok: usize,
    pub timeout: usize,
    pub dns_fail: usize,
    pub rows: Vec<DomainRow>,
    pub fakeip_stub_count: usize,
    pub isp_stubs: Vec<(String, usize)>,
    pub local_stubs: Vec<(String, usize)>,
    pub real_dns_fail: usize,
    pub no_ipv6_count: usize,
}

// ===================== TCP 16–20 KB (test 3) =====================

#[derive(Clone, Debug, Default)]
pub struct Tcp16Row {
    pub id: String,
    pub asn: String,
    pub provider: String,
    pub ip: String,
    pub port: u16,
    pub status: String,
    /// ok | err | warn | muted
    pub kind: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default)]
pub struct Tcp16Summary {
    pub total: usize,
    pub ok: usize,
    pub blocked: usize,
    pub mixed: usize,
    pub elapsed_ms: u64,
    pub rows: Vec<Tcp16Row>,
}

// ===================== Whitelist SNI (test 4) =====================

#[derive(Clone, Debug, Default)]
pub struct SniGroup {
    pub asn: String,
    pub ip: String,
    pub provider: String,
    pub found: Vec<String>,
    pub found_notes: Vec<String>,
    pub ban_after: bool,
    pub ban_detail: String,
    /// found | ban | not_found
    pub status: String,
}

#[derive(Clone, Debug, Default)]
pub struct SniSummary {
    pub groups: Vec<SniGroup>,
    pub checked: usize,
    pub detected_as: usize,
    pub found_as: usize,
    pub no_blocked_as: bool,
    pub sni_total: usize,
}

// ===================== Telegram (test 5) =====================

#[derive(Clone, Debug, Default)]
pub struct DcRow {
    pub name: String,
    pub ip: String,
    pub reachable: bool,
    pub ms: Option<u128>,
}

#[derive(Clone, Debug, Default)]
pub struct TgSpeed {
    pub status: String, // ok | stalled | slow | blocked | error
    pub avg_bps: f64,
    pub peak_bps: f64,
    pub bytes: u64,
    pub duration_s: f64,
    pub drop_at_sec: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct TelegramSummary {
    pub dc_ok: usize,
    pub dc_total: usize,
    pub dc_rows: Vec<DcRow>,
    pub download: TgSpeed,
    pub upload: TgSpeed,
    pub verdict: String,
}
