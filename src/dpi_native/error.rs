//! Network error types and DPI status classification.
//!
//! Status names and classification branches mirror
//! `utils/error_classifier.py` of Runnin4ik/dpi-detector 4.2.4 (MIT).
use std::fmt;
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Init,
    TcpConnect,
    /// Mirrors the upstream stage list; kept for the status classification table.
    #[allow(dead_code)]
    TcpConnected,
    TlsHandshake,
    TlsConnected,
    SendingData,
    ReadingData,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Init => "init",
            Stage::TcpConnect => "tcp_connect",
            Stage::TcpConnected => "tcp_connected",
            Stage::TlsHandshake => "tls_handshake",
            Stage::TlsConnected => "tls_connected",
            Stage::SendingData => "sending_data",
            Stage::ReadingData => "reading_data",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrKind {
    ConnectTimeout,
    ReadTimeout,
    WriteTimeout,
    PoolTimeout,
    Reset,
    Refused,
    Aborted,
    BrokenPipe,
    Eof,
    Dns,
    DnsNotFound,
    Ssl,
    /// TLS alert code; Schannel reports most alerts through status codes that
    /// `classify_ssl` maps by message, the variant keeps the upstream mapping.
    #[allow(dead_code)]
    SslAlert(u8),
    NetUnreach,
    HostUnreach,
    Proxy,
    Other,
}

#[derive(Clone, Debug)]
pub struct NetError {
    pub kind: ErrKind,
    pub stage: Stage,
    pub code: Option<u32>,
    pub message: String,
}

impl NetError {
    pub fn new(kind: ErrKind, stage: Stage, message: impl Into<String>) -> Self {
        NetError {
            kind,
            stage,
            code: None,
            message: message.into(),
        }
    }
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl From<io::Error> for NetError {
    fn from(e: io::Error) -> Self {
        let kind = match e.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => ErrKind::ReadTimeout,
            io::ErrorKind::ConnectionReset => ErrKind::Reset,
            io::ErrorKind::ConnectionRefused => ErrKind::Refused,
            io::ErrorKind::ConnectionAborted => ErrKind::Aborted,
            io::ErrorKind::BrokenPipe => ErrKind::BrokenPipe,
            io::ErrorKind::UnexpectedEof => ErrKind::Eof,
            _ => {
                // Raw WSA errors often arrive as Other with os error 10054 etc.
                match e.raw_os_error() {
                    Some(10054) => ErrKind::Reset,
                    Some(10061) => ErrKind::Refused,
                    Some(10060) => ErrKind::ConnectTimeout,
                    Some(10053) => ErrKind::Aborted,
                    Some(10051) => ErrKind::NetUnreach,
                    Some(10065) => ErrKind::HostUnreach,
                    _ => ErrKind::Other,
                }
            }
        };
        NetError {
            kind,
            stage: Stage::Init,
            code: e.raw_os_error().map(|v| v as u32),
            message: e.to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Classified {
    pub status: String,
    /// ok | warn | err | muted | fake
    pub kind: String,
    pub detail: String,
}

impl Classified {
    pub fn new(status: &str, kind: &str, detail: impl Into<String>) -> Classified {
        Classified {
            status: status.to_string(),
            kind: kind.to_string(),
            detail: detail.into(),
        }
    }
}

pub fn status_is_blocked(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_uppercase().as_str(),
        "BLOCKED"
            | "ISP PAGE"
            | "TCP16-20"
            | "TLS RST"
            | "TLS ALERT"
            | "TLS BLOCK"
            | "TLS MITM"
            | "TLS SPOOF"
            | "TLS EOF"
            | "TLS DPI"
            | "TCP RST"
            | "TCP ABORT"
    )
}

pub fn classify_ssl(e: &NetError, bytes: usize, stage: Stage) -> Classified {
    let mut msg = e.message.to_lowercase();
    if let Some(c) = e.code {
        msg.push_str(&format!(" 0x{c:08x} {c}"));
    }
    if let ErrKind::SslAlert(code) = e.kind {
        return match code {
            112 => Classified::new("TLS ALERT", "err", "SNI Block (Unrecognized Name)"),
            40 => Classified::new("TLS ALERT", "err", "DPI Alert (Handshake Failure)"),
            70 => Classified::new("TLS BLOCK", "err", "Protocol Version Alert"),
            _ => Classified::new("TLS ALERT", "err", "Fake TLS Alert"),
        };
    }
    if msg.contains("wrong version") || msg.contains("wrong_version") {
        return Classified::new("TLS SPOOF", "err", "Wrong Version response");
    }
    if msg.contains("record overflow")
        || msg.contains("oversized")
        || msg.contains("record layer failure")
        || msg.contains("decode error")
        || msg.contains("decoding error")
        || msg.contains("illegal parameter")
        || msg.contains("illegal_parameter")
    {
        return Classified::new("TLS SPOOF", "err", "Garbage Data response");
    }
    if msg.contains("unknown ca") || msg.contains("unable to get local issuer") || msg.contains("untrusted")
        || msg.contains("0x80090325")
    {
        return Classified::new("NO CA BUNDLE", "warn", "Root certificates are missing");
    }
    if msg.contains("expired") || msg.contains("0x80090328") {
        return Classified::new("TLS MITM", "err", "Cert expired");
    }
    if msg.contains("self-signed") || msg.contains("0x80090327") {
        return Classified::new("TLS MITM", "err", "Self-signed cert");
    }
    if msg.contains("hostname mismatch") || msg.contains("wrong principal") || msg.contains("0x80090322") {
        return Classified::new("TLS MITM", "err", "Hostname mismatch");
    }
    if msg.contains("certificate") || msg.contains("0x8009032") {
        return Classified::new("TLS MITM", "err", "Certificate substitution");
    }
    if msg.contains("eof") || msg.contains("unexpected eof") || msg.contains("closed") {
        if bytes == 0 || stage == Stage::TlsHandshake {
            return Classified::new("TLS RST", "err", "TCP RST on ClientHello");
        }
        return Classified::new(
            "TLS EOF",
            "err",
            if bytes > 0 { "EOF while transferring data" } else { "Silent EOF after handshake" },
        );
    }
    if msg.contains("unsupported") || msg.contains("protocol_version") || msg.contains("protocol version")
        || msg.contains("no tls")
    {
        if stage == Stage::TlsHandshake && msg.contains("unsupported") {
            return Classified::new("NO TLS1.3", "err", "Server has no TLS 1.3");
        }
        return Classified::new("NO TLS1.3", "err", "Server has no TLS 1.3");
    }
    if msg.contains("0x80090326") || msg.contains("illegal message") || msg.contains("alert") {
        return Classified::new("TLS ALERT", "err", "TLS alert");
    }
    Classified::new("UNKNOWN", "err", format!("SSL: {}", e.message))
}

pub fn classify_connect(e: &NetError, bytes: usize, stage: Stage) -> Classified {
    let st = if e.stage != Stage::Init { e.stage } else { stage };
    let msg = format!("{} 0x{:08x}", e.message.to_lowercase(), e.code.unwrap_or(0));
    if e.kind == ErrKind::PoolTimeout {
        return Classified::new("POOL TIMEOUT", "err", "Not enough sockets, reduce concurrency");
    }
    if matches!(e.kind, ErrKind::ConnectTimeout)
        || (msg.contains("timed out") && e.kind != ErrKind::ReadTimeout)
    {
        return match st {
            Stage::TlsHandshake => Classified::new("TLS DROP", "err", "TLS Handshake timeout"),
            Stage::TcpConnect => Classified::new("SYN DROP", "err", "TCP SYN timeout"),
            Stage::SendingData => Classified::new("SEND TIMEOUT", "err", "Data send timeout"),
            Stage::ReadingData => Classified::new("READ TIMEOUT", "err", "Data read timeout"),
            _ => Classified::new("TIMEOUT", "err", &format!("Timeout ({})", st.as_str())),
        };
    }
    if matches!(e.kind, ErrKind::Dns | ErrKind::DnsNotFound) {
        let detail = if e.kind == ErrKind::DnsNotFound || msg.contains("11001") || msg.contains("not found") {
            "Domain not found"
        } else {
            "DNS error"
        };
        return Classified::new("DNS FAIL", "warn", detail);
    }
    if matches!(e.kind, ErrKind::Ssl | ErrKind::SslAlert(_)) {
        return classify_ssl(e, bytes, st);
    }
    if e.kind == ErrKind::Refused {
        return Classified::new("REFUSED", "err", "TCP connection refused");
    }
    if e.kind == ErrKind::Reset {
        if st == Stage::TlsHandshake {
            return Classified::new("TLS RST", "err", "TCP RST on ClientHello");
        }
        if st == Stage::TlsConnected {
            return Classified::new("TLS RST", "err", "TCP RST after handshake");
        }
        return Classified::new("TCP RST", "err", "TCP connection reset");
    }
    if e.kind == ErrKind::Aborted {
        if matches!(st, Stage::TlsHandshake | Stage::TlsConnected) {
            return Classified::new("TLS ABORT", "err", "Connection aborted");
        }
        return Classified::new("TCP ABORT", "err", "TCP connection aborted");
    }
    if matches!(e.kind, ErrKind::ReadTimeout | ErrKind::WriteTimeout) {
        return match st {
            Stage::TlsHandshake => Classified::new("TLS DROP", "err", "TLS Handshake timeout"),
            Stage::TcpConnect => Classified::new("SYN DROP", "err", "TCP SYN timeout"),
            Stage::SendingData => Classified::new("SEND TIMEOUT", "err", "Data send timeout"),
            _ => Classified::new("TIMEOUT", "err", &format!("Timeout ({})", st.as_str())),
        };
    }
    if e.kind == ErrKind::NetUnreach {
        return Classified::new("NET UNREACH", "err", "No route to network");
    }
    if e.kind == ErrKind::HostUnreach {
        return Classified::new("HOST UNREACH", "err", "No route to host");
    }
    if e.kind == ErrKind::Proxy {
        return Classified::new("PROXY ERR", "err", "Proxy connection failed");
    }
    if msg.contains("all connection attempts failed") {
        return Classified::new("REFUSED", "err", "TCP connection refused");
    }
    Classified::new("UNKNOWN", "err", format!("Connect error: {}", e.message))
}

pub fn classify_read(e: &NetError, bytes: usize, stage: Stage) -> Classified {
    let st = if e.stage != Stage::Init { e.stage } else { stage };
    match e.kind {
        ErrKind::Reset => {
            if st == Stage::TlsHandshake {
                return Classified::new("TLS RST", "err", "TCP RST on ClientHello");
            }
            if st == Stage::TlsConnected {
                return Classified::new("TLS RST", "err", "TCP RST after handshake");
            }
            Classified::new("TCP RST", "err", "TCP connection reset")
        }
        ErrKind::Aborted => {
            if matches!(st, Stage::TlsHandshake | Stage::TlsConnected) {
                return Classified::new("TLS ABORT", "err", "Connection aborted");
            }
            Classified::new("TCP ABORT", "err", "TCP connection aborted")
        }
        ErrKind::BrokenPipe => Classified::new("RST", "err", "Broken pipe"),
        ErrKind::SslAlert(_) | ErrKind::Ssl => classify_ssl(e, bytes, st),
        ErrKind::ReadTimeout | ErrKind::WriteTimeout => {
            if matches!(st, Stage::TlsConnected | Stage::ReadingData) {
                return Classified::new("READ TIMEOUT", "err", "No response after handshake");
            }
            if st == Stage::SendingData {
                return Classified::new("SEND TIMEOUT", "err", "Server is not accepting data");
            }
            Classified::new("TIMEOUT", "err", &format!("Timeout ({})", st.as_str()))
        }
        ErrKind::Eof => {
            if st == Stage::TlsHandshake {
                Classified::new("TLS RST", "err", "TCP RST on ClientHello")
            } else if st == Stage::TlsConnected {
                Classified::new(
                    "TLS EOF",
                    "err",
                    if bytes > 0 { "EOF while transferring data" } else { "Silent EOF after handshake" },
                )
            } else {
                Classified::new("ABORT", "err", "Closed early")
            }
        }
        ErrKind::Dns | ErrKind::DnsNotFound => Classified::new("DNS FAIL", "warn", "DNS error"),
        ErrKind::ConnectTimeout => Classified::new("TIMEOUT", "err", "Connect timeout"),
        ErrKind::Refused => Classified::new("REFUSED", "err", "TCP connection refused"),
        _ => Classified::new("UNKNOWN", "err", format!("Read error: {}", e.message)),
    }
}
