//! Network layer for the native DPI engine: TCP/TLS connections, HTTP/1.1,
//! HTTP/SOCKS5 proxies, host pinning and small helpers.
use super::config;
use super::error::{ErrKind, NetError, Stage};
use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

// ===================== TLS (Schannel) =====================

#[repr(C)]
#[derive(Clone, Copy)]
struct SecHandle {
    dw_lower: usize,
    dw_upper: usize,
}

impl SecHandle {
    fn zero() -> SecHandle {
        SecHandle { dw_lower: 0, dw_upper: 0 }
    }
}

#[repr(C)]
struct SecBuffer {
    cb_buffer: u32,
    buffer_type: u32,
    pv_buffer: *mut c_void,
}

#[repr(C)]
struct SecBufferDesc {
    ul_version: u32,
    c_buffers: u32,
    p_buffers: *mut SecBuffer,
}

/// `TLS_PARAMETERS` from schannel.h (SCHANNEL_USE_BLACKLISTS layout).
#[repr(C)]
struct TlsParameters {
    c_alpn_ids: u32,
    rgstr_alpn_ids: *mut c_void,
    grbit_disabled_protocols: u32,
    c_disabled_crypto: u32,
    p_disabled_crypto: *mut c_void,
    dw_flags: u32,
}

/// `SCH_CREDENTIALS` (version 5): unlike the legacy `SCHANNEL_CRED`, it
/// enables TLS 1.3 on Windows 11.
#[repr(C)]
struct SchCredentials {
    dw_version: u32,
    dw_cred_format: u32,
    c_creds: u32,
    pa_cred: *mut c_void,
    h_root_store: *mut c_void,
    c_mappers: u32,
    aph_mappers: *mut c_void,
    dw_session_lifespan: u32,
    dw_flags: u32,
    c_tls_parameters: u32,
    p_tls_parameters: *mut TlsParameters,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SecPkgContextStreamSizes {
    cb_header: u32,
    cb_trailer: u32,
    cb_maximum_message: u32,
    c_buffers: u32,
    cb_block_size: u32,
}

#[link(name = "secur32", kind = "raw-dylib")]
extern "system" {
    fn AcquireCredentialsHandleW(
        psz_principal: *const u16,
        psz_package: *const u16,
        f_credential_use: u32,
        pv_logon_id: *mut c_void,
        p_auth_data: *mut c_void,
        p_get_key_fn: *mut c_void,
        pv_get_key_argument: *mut c_void,
        ph_credential: *mut SecHandle,
        pts_expiry: *mut i64,
    ) -> i32;
    fn InitializeSecurityContextW(
        ph_credential: *mut SecHandle,
        ph_context: *mut SecHandle,
        psz_target_name: *const u16,
        f_context_req: u32,
        reserved1: u32,
        target_data_rep: u32,
        p_input: *mut SecBufferDesc,
        reserved2: u32,
        ph_new_context: *mut SecHandle,
        p_output: *mut SecBufferDesc,
        pf_context_attr: *mut u32,
        pts_expiry: *mut i64,
    ) -> i32;
    fn QueryContextAttributesW(ph_context: *mut SecHandle, ul_attribute: u32, p_buffer: *mut c_void) -> i32;
    fn EncryptMessage(ph_context: *mut SecHandle, f_qop: u32, p_message: *mut SecBufferDesc, message_seq_no: u32) -> i32;
    fn DecryptMessage(ph_context: *mut SecHandle, p_message: *mut SecBufferDesc, message_seq_no: u32, pf_qop: *mut u32) -> i32;
    fn FreeCredentialsHandle(ph_credential: *mut SecHandle) -> i32;
    fn DeleteSecurityContext(ph_context: *mut SecHandle) -> i32;
    fn FreeContextBuffer(pv_context_buffer: *mut c_void) -> i32;
}

const SEC_E_OK: i32 = 0;
const SEC_I_CONTINUE_NEEDED: i32 = 0x0009_0312;
const SEC_I_CONTEXT_EXPIRED: i32 = 0x0009_0317;
const SEC_E_INCOMPLETE_MESSAGE: i32 = 0x8009_0318u32 as i32;
const SEC_I_INCOMPLETE_CREDENTIALS: i32 = 0x0009_0320;
const SEC_I_RENEGOTIATE: i32 = 0x0009_0321;
const SECPKG_ATTR_STREAM_SIZES: u32 = 4;
const SECPKG_CRED_OUTBOUND: u32 = 2;
const SECURITY_NATIVE_DREP: u32 = 0x10;
const SECBUFFER_EMPTY: u32 = 0;
const SECBUFFER_DATA: u32 = 1;
const SECBUFFER_TOKEN: u32 = 2;
const SECBUFFER_EXTRA: u32 = 5;
const SECBUFFER_STREAM_TRAILER: u32 = 6;
const SECBUFFER_STREAM_HEADER: u32 = 7;
const SECBUFFER_ALERT: u32 = 17;
const SCH_CREDENTIALS_VERSION: u32 = 5;
const SCH_CRED_NO_SERVERNAME_CHECK: u32 = 0x0000_0004;
const SCH_CRED_MANUAL_CRED_VALIDATION: u32 = 0x0000_0008;
const SCH_CRED_NO_DEFAULT_CREDS: u32 = 0x0000_0010;
const SCH_CRED_AUTO_CRED_VALIDATION: u32 = 0x0000_0020;
const SCH_USE_STRONG_CRYPTO: u32 = 0x0040_0000;
const ISC_REQ_REPLAY_DETECT: u32 = 0x0000_0004;
const ISC_REQ_SEQUENCE_DETECT: u32 = 0x0000_0008;
const ISC_REQ_CONFIDENTIALITY: u32 = 0x0000_0010;
const ISC_REQ_USE_SUPPLIED_CREDS: u32 = 0x0000_0080;
const ISC_REQ_ALLOCATE_MEMORY: u32 = 0x0000_0100;
const ISC_REQ_STREAM: u32 = 0x0000_8000;
const ISC_REQ_INTEGRITY: u32 = 0x0001_0000;
const INIT_REQUESTS: u32 = ISC_REQ_CONFIDENTIALITY
    | ISC_REQ_INTEGRITY
    | ISC_REQ_REPLAY_DETECT
    | ISC_REQ_SEQUENCE_DETECT
    | ISC_REQ_ALLOCATE_MEMORY
    | ISC_REQ_STREAM
    | ISC_REQ_USE_SUPPLIED_CREDS;

const SP_PROT_SSL3_CLIENT: u32 = 0x0000_0020;
const SP_PROT_TLS1_0_CLIENT: u32 = 0x0000_0080;
const SP_PROT_TLS1_1_CLIENT: u32 = 0x0000_0100;
const SP_PROT_TLS1_2_CLIENT: u32 = 0x0000_0800;
const SP_PROT_TLS1_3_CLIENT: u32 = 0x0000_2000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn secbuf(buffer_type: u32, ptr: *mut u8, len: u32) -> SecBuffer {
    SecBuffer { cb_buffer: len, buffer_type, pv_buffer: ptr as *mut c_void }
}

fn secbuf_null(buffer_type: u32) -> SecBuffer {
    SecBuffer { cb_buffer: 0, buffer_type, pv_buffer: std::ptr::null_mut() }
}

fn secbuf_desc(bufs: &mut [SecBuffer]) -> SecBufferDesc {
    SecBufferDesc { ul_version: 0, c_buffers: bufs.len() as u32, p_buffers: bufs.as_mut_ptr() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TlsMode {
    Any,
    Tls12,
    Tls13,
}

#[derive(Clone, Debug)]
pub struct TlsOpts {
    pub sni: String,
    pub insecure: bool,
    pub mode: TlsMode,
}

impl TlsOpts {
    pub fn insecure(sni: &str) -> TlsOpts {
        TlsOpts { sni: sni.to_string(), insecure: true, mode: TlsMode::Any }
    }
    pub fn secure(sni: &str) -> TlsOpts {
        TlsOpts { sni: sni.to_string(), insecure: false, mode: TlsMode::Any }
    }
}

struct TlsState {
    ctx: SecHandle,
    raw: Vec<u8>,
    plain: std::collections::VecDeque<u8>,
    eof: bool,
    failed: bool,
}

pub enum RawStream {
    Tcp(TcpStream),
    Outer(Box<TlsStream>),
}

impl RawStream {
    fn read_some(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            RawStream::Tcp(t) => t.read(buf),
            RawStream::Outer(t) => t.read_plain(buf),
        }
    }
    fn write_all_raw(&mut self, data: &[u8]) -> std::io::Result<()> {
        match self {
            RawStream::Tcp(t) => t.write_all(data),
            RawStream::Outer(t) => t.write_all_encrypted(data),
        }
    }
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            RawStream::Tcp(t) => t.set_read_timeout(timeout),
            RawStream::Outer(t) => t.tcp.set_read_timeout(timeout),
        }
    }
    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            RawStream::Tcp(t) => t.set_write_timeout(timeout),
            RawStream::Outer(t) => t.tcp.set_write_timeout(timeout),
        }
    }
}

pub struct TlsStream {
    tcp: RawStream,
    cred: SecHandle,
    /// SNI target name (wide string) reused by post-handshake renegotiation.
    target: Vec<u16>,
    sizes: SecPkgContextStreamSizes,
    state: Mutex<TlsState>,
}

impl Drop for TlsStream {
    fn drop(&mut self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            DeleteSecurityContext(&mut st.ctx);
            FreeCredentialsHandle(&mut self.cred);
        }
    }
}

fn io_to_net(e: std::io::Error, stage: Stage) -> NetError {
    let msg = e.to_string();
    if e.kind() == std::io::ErrorKind::Other && msg.starts_with("tls_") {
        let code = msg.rsplit('_').next().and_then(|s| u32::from_str_radix(s, 16).ok());
        return NetError { kind: ErrKind::Ssl, stage, code, message: msg };
    }
    let mut ne = NetError::from(e);
    ne.stage = stage;
    ne
}

enum DecryptStep {
    /// Decrypted (or consumed) data; check plain/buffer again.
    Progress,
    /// Not enough data for a full TLS record; read more from the socket.
    Incomplete,
    Eof,
    /// Post-handshake message (TLS 1.3 NewSessionTicket) or renegotiation.
    Renegotiate,
}

fn decrypt_step(
    ctx: &mut SecHandle,
    raw: &mut Vec<u8>,
    plain: &mut std::collections::VecDeque<u8>,
) -> std::io::Result<DecryptStep> {
    if raw.is_empty() {
        return Ok(DecryptStep::Incomplete);
    }
    let raw_ptr = raw.as_ptr() as usize;
    let raw_len = raw.len();
    let mut bufs = [
        secbuf(SECBUFFER_DATA, raw.as_mut_ptr(), raw_len as u32),
        secbuf_null(SECBUFFER_EMPTY),
        secbuf_null(SECBUFFER_EMPTY),
        secbuf_null(SECBUFFER_EMPTY),
    ];
    let mut desc = secbuf_desc(&mut bufs);
    let status = unsafe { DecryptMessage(ctx, &mut desc, 0, std::ptr::null_mut()) };
    match status {
        SEC_E_OK => {
            let mut decrypted = Vec::new();
            if bufs[1].buffer_type == SECBUFFER_DATA && bufs[1].cb_buffer > 0 {
                let start = (bufs[1].pv_buffer as usize).saturating_sub(raw_ptr);
                let end = start.saturating_add(bufs[1].cb_buffer as usize);
                if end > raw_len || start > end {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        "tls_decrypt_bounds",
                    ));
                }
                decrypted.extend_from_slice(&raw[start..end]);
            }
            let extra = if bufs[3].buffer_type == SECBUFFER_EXTRA {
                bufs[3].cb_buffer as usize
            } else {
                0
            };
            let consumed = raw_len.saturating_sub(extra);
            raw.drain(..consumed);
            plain.extend(decrypted);
            Ok(DecryptStep::Progress)
        }
        SEC_E_INCOMPLETE_MESSAGE => Ok(DecryptStep::Incomplete),
        SEC_I_CONTEXT_EXPIRED => {
            raw.clear();
            Ok(DecryptStep::Eof)
        }
        SEC_I_RENEGOTIATE => {
            let extra = if bufs[3].buffer_type == SECBUFFER_EXTRA {
                bufs[3].cb_buffer as usize
            } else {
                0
            };
            let consumed = raw_len.saturating_sub(extra);
            raw.drain(..consumed);
            Ok(DecryptStep::Renegotiate)
        }
        other => Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("tls_decrypt_{:08x}", other as u32),
        )),
    }
}

/// Continues the handshake after `DecryptMessage` returned `SEC_I_RENEGOTIATE`
/// (in TLS 1.3 this happens for post-handshake messages such as
/// NewSessionTicket): the unconsumed bytes are passed to
/// `InitializeSecurityContextW` until it completes, and any reply token is
/// sent back over the connection.
fn tls_renegotiate(
    cred: &SecHandle,
    target: &[u16],
    st: &mut TlsState,
    tcp: &mut RawStream,
) -> std::io::Result<()> {
    let mut enc_in = std::mem::take(&mut st.raw);
    let started = Instant::now();
    let deadline = Duration::from_secs(15);
    loop {
        if started.elapsed() > deadline {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "TLS renegotiation timeout",
            ));
        }
        let mut in_bufs = [
            secbuf(
                SECBUFFER_TOKEN,
                if enc_in.is_empty() { std::ptr::null_mut() } else { enc_in.as_mut_ptr() },
                enc_in.len() as u32,
            ),
            secbuf_null(SECBUFFER_EMPTY),
        ];
        let mut in_desc = secbuf_desc(&mut in_bufs);
        let mut out_bufs = [
            secbuf_null(SECBUFFER_TOKEN),
            secbuf_null(SECBUFFER_ALERT),
            secbuf_null(SECBUFFER_EMPTY),
        ];
        let mut out_desc = secbuf_desc(&mut out_bufs);
        let mut attrs: u32 = 0;
        let status = unsafe {
            InitializeSecurityContextW(
                cred as *const SecHandle as *mut SecHandle,
                &mut st.ctx,
                target.as_ptr(),
                INIT_REQUESTS,
                0,
                SECURITY_NATIVE_DREP,
                &mut in_desc,
                0,
                std::ptr::null_mut(),
                &mut out_desc,
                &mut attrs,
                std::ptr::null_mut(),
            )
        };
        let mut token = Vec::new();
        if !out_bufs[0].pv_buffer.is_null() && out_bufs[0].cb_buffer > 0 {
            token.extend_from_slice(unsafe {
                std::slice::from_raw_parts(
                    out_bufs[0].pv_buffer as *const u8,
                    out_bufs[0].cb_buffer as usize,
                )
            });
        }
        for b in &out_bufs[..2] {
            if !b.pv_buffer.is_null() {
                unsafe { FreeContextBuffer(b.pv_buffer) };
            }
        }
        if !token.is_empty() {
            tcp.write_all_raw(&token).map_err(|e| {
                std::io::Error::new(e.kind(), e.to_string())
            })?;
        }
        let consumed = if in_bufs[1].buffer_type == SECBUFFER_EXTRA {
            enc_in.len().saturating_sub(in_bufs[1].cb_buffer as usize)
        } else {
            enc_in.len()
        };
        match status {
            SEC_E_OK => {
                enc_in.drain(..consumed);
                st.raw = enc_in;
                return Ok(());
            }
            SEC_I_CONTINUE_NEEDED => {
                enc_in.drain(..consumed);
                if enc_in.is_empty() {
                    let mut tmp = [0u8; 16384];
                    match tcp.read_some(&mut tmp) {
                        Ok(0) => {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::UnexpectedEof,
                                "eof during TLS renegotiation",
                            ))
                        }
                        Ok(n) => enc_in.extend_from_slice(&tmp[..n]),
                        Err(e) => return Err(e),
                    }
                }
            }
            SEC_E_INCOMPLETE_MESSAGE => {
                let mut tmp = [0u8; 16384];
                match tcp.read_some(&mut tmp) {
                    Ok(0) => {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::UnexpectedEof,
                            "eof during TLS renegotiation",
                        ))
                    }
                    Ok(n) => enc_in.extend_from_slice(&tmp[..n]),
                    Err(e) => return Err(e),
                }
            }
            other => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    format!("tls_renegotiate_{:08x}", other as u32),
                ))
            }
        }
    }
}

impl TlsStream {
    fn connect(mut tcp: RawStream, opts: &TlsOpts, timeout: Duration) -> Result<TlsStream, NetError> {
        let timeout = timeout.max(Duration::from_secs(1));
        let _ = tcp.set_read_timeout(Some(timeout));
        let _ = tcp.set_write_timeout(Some(timeout));
        let mut cred = SecHandle::zero();
        let mut flags = SCH_USE_STRONG_CRYPTO | SCH_CRED_NO_DEFAULT_CREDS;
        if opts.insecure {
            flags |= SCH_CRED_NO_SERVERNAME_CHECK | SCH_CRED_MANUAL_CRED_VALIDATION;
        } else {
            flags |= SCH_CRED_AUTO_CRED_VALIDATION;
            if opts.sni.parse::<IpAddr>().is_ok() {
                flags |= SCH_CRED_NO_SERVERNAME_CHECK;
            }
        }
        // TLS 1.0/1.1/SSL3 are disabled like in Python's default context.
        let mut disabled = SP_PROT_SSL3_CLIENT | SP_PROT_TLS1_0_CLIENT | SP_PROT_TLS1_1_CLIENT;
        match opts.mode {
            TlsMode::Any => {}
            TlsMode::Tls12 => disabled |= SP_PROT_TLS1_3_CLIENT,
            TlsMode::Tls13 => disabled |= SP_PROT_TLS1_2_CLIENT,
        }
        let mut tls_params = TlsParameters {
            c_alpn_ids: 0,
            rgstr_alpn_ids: std::ptr::null_mut(),
            grbit_disabled_protocols: disabled,
            c_disabled_crypto: 0,
            p_disabled_crypto: std::ptr::null_mut(),
            dw_flags: 0,
        };
        let mut sc: SchCredentials = unsafe { std::mem::zeroed() };
        sc.dw_version = SCH_CREDENTIALS_VERSION;
        sc.dw_flags = flags;
        sc.c_tls_parameters = 1;
        sc.p_tls_parameters = &mut tls_params as *mut TlsParameters;
        let pkg = wide("Microsoft Unified Security Protocol Provider");
        let status = unsafe {
            AcquireCredentialsHandleW(
                std::ptr::null(),
                pkg.as_ptr(),
                SECPKG_CRED_OUTBOUND,
                std::ptr::null_mut(),
                &mut sc as *mut SchCredentials as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut cred,
                std::ptr::null_mut(),
            )
        };
        if status != SEC_E_OK {
            return Err(NetError { kind: ErrKind::Ssl, stage: Stage::TlsHandshake, code: Some(status as u32), message: format!("tls_cred_{:08x}", status as u32) });
        }
        let mut ctx = SecHandle::zero();
        let target = wide(&opts.sni);
        let mut enc_in: Vec<u8> = Vec::new();
        let mut first = true;
        let mut attrs: u32 = 0;
        let started = Instant::now();
        let mut ctx_created = false;
        let result: Result<(SecPkgContextStreamSizes, Vec<u8>), NetError> = (|| loop {
            if started.elapsed() > timeout + Duration::from_secs(1) {
                return Err(NetError::new(ErrKind::ConnectTimeout, Stage::TlsHandshake, "TLS handshake timeout"));
            }
            let mut in_bufs = [
                secbuf(
                    SECBUFFER_TOKEN,
                    if enc_in.is_empty() { std::ptr::null_mut() } else { enc_in.as_mut_ptr() },
                    enc_in.len() as u32,
                ),
                secbuf_null(SECBUFFER_EMPTY),
            ];
            let mut in_desc = secbuf_desc(&mut in_bufs);
            let mut out_bufs = [secbuf_null(SECBUFFER_TOKEN), secbuf_null(SECBUFFER_ALERT), secbuf_null(SECBUFFER_EMPTY)];
            let mut out_desc = secbuf_desc(&mut out_bufs);
            let (ph_context, ph_new_context, p_input) = if first {
                (std::ptr::null_mut(), &mut ctx as *mut SecHandle, std::ptr::null_mut())
            } else {
                (&mut ctx as *mut SecHandle, std::ptr::null_mut(), &mut in_desc as *mut SecBufferDesc)
            };
            let status = unsafe {
                InitializeSecurityContextW(
                    &mut cred,
                    ph_context,
                    target.as_ptr(),
                    INIT_REQUESTS,
                    0,
                    SECURITY_NATIVE_DREP,
                    p_input,
                    0,
                    ph_new_context,
                    &mut out_desc,
                    &mut attrs,
                    std::ptr::null_mut(),
                )
            };
            first = false;
            ctx_created = true;
            let mut token = Vec::new();
            if !out_bufs[0].pv_buffer.is_null() && out_bufs[0].cb_buffer > 0 {
                token.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(out_bufs[0].pv_buffer as *const u8, out_bufs[0].cb_buffer as usize)
                });
            }
            for b in &out_bufs[..2] {
                if !b.pv_buffer.is_null() {
                    unsafe { FreeContextBuffer(b.pv_buffer) };
                }
            }
            if !token.is_empty() && tcp.write_all_raw(&token).is_err() {
                return Err(NetError::new(ErrKind::Reset, Stage::TlsHandshake, "reset while sending handshake"));
            }
            let consumed = if in_bufs[1].buffer_type == SECBUFFER_EXTRA {
                enc_in.len().saturating_sub(in_bufs[1].cb_buffer as usize)
            } else {
                enc_in.len()
            };
            match status {
                SEC_E_OK => {
                    enc_in.drain(..consumed);
                    let mut sizes: SecPkgContextStreamSizes = unsafe { std::mem::zeroed() };
                    let q = unsafe {
                        QueryContextAttributesW(&mut ctx, SECPKG_ATTR_STREAM_SIZES, &mut sizes as *mut _ as *mut c_void)
                    };
                    if q != SEC_E_OK {
                        return Err(NetError { kind: ErrKind::Ssl, stage: Stage::TlsHandshake, code: Some(q as u32), message: format!("tls_sizes_{:08x}", q as u32) });
                    }
                    return Ok((sizes, enc_in));
                }
                SEC_I_CONTINUE_NEEDED => {
                    enc_in.drain(..consumed);
                    if enc_in.is_empty() {
                        let mut tmp = [0u8; 16384];
                        match tcp.read_some(&mut tmp) {
                            Ok(0) => return Err(NetError::new(ErrKind::Eof, Stage::TlsHandshake, "eof during TLS handshake")),
                            Ok(n) => enc_in.extend_from_slice(&tmp[..n]),
                            Err(e) => {
                                let mut ne = io_to_net(e, Stage::TlsHandshake);
                                if ne.kind == ErrKind::ReadTimeout { ne.kind = ErrKind::ConnectTimeout; }
                                return Err(ne);
                            }
                        }
                    }
                }
                SEC_E_INCOMPLETE_MESSAGE => {
                    let mut tmp = [0u8; 16384];
                    match tcp.read_some(&mut tmp) {
                        Ok(0) => return Err(NetError::new(ErrKind::Eof, Stage::TlsHandshake, "eof during TLS handshake")),
                        Ok(n) => enc_in.extend_from_slice(&tmp[..n]),
                        Err(e) => {
                            let mut ne = io_to_net(e, Stage::TlsHandshake);
                            if ne.kind == ErrKind::ReadTimeout { ne.kind = ErrKind::ConnectTimeout; }
                            return Err(ne);
                        }
                    }
                }
                SEC_I_INCOMPLETE_CREDENTIALS => {
                    return Err(NetError { kind: ErrKind::Ssl, stage: Stage::TlsHandshake, code: Some(status as u32), message: "tls_incomplete_credentials".into() });
                }
                other => {
                    return Err(NetError { kind: ErrKind::Ssl, stage: Stage::TlsHandshake, code: Some(other as u32), message: format!("tls_handshake_{:08x}", other as u32) });
                }
            }
        })();
        match result {
            Ok((sizes, leftover)) => Ok(TlsStream {
                tcp,
                cred,
                target: target.clone(),
                sizes,
                state: Mutex::new(TlsState {
                    ctx,
                    raw: leftover,
                    plain: std::collections::VecDeque::new(),
                    eof: false,
                    failed: false,
                }),
            }),
            Err(e) => {
                unsafe {
                    if ctx_created { DeleteSecurityContext(&mut ctx); }
                    FreeCredentialsHandle(&mut cred);
                }
                Err(e)
            }
        }
    }

    fn write_all_encrypted(&mut self, data: &[u8]) -> std::io::Result<()> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.failed {
            return Err(std::io::Error::new(std::io::ErrorKind::Other, "tls_failed"));
        }
        let header = self.sizes.cb_header as usize;
        let trailer = self.sizes.cb_trailer as usize;
        let max_msg = (self.sizes.cb_maximum_message as usize).max(1);
        let mut off = 0;
        while off < data.len() {
            let chunk_len = (data.len() - off).min(max_msg);
            let mut buf = vec![0u8; header + chunk_len + trailer];
            {
                let (header_part, rest) = buf.split_at_mut(header);
                let (data_part, trailer_part) = rest.split_at_mut(chunk_len);
                data_part.copy_from_slice(&data[off..off + chunk_len]);
                let mut bufs = [
                    secbuf(SECBUFFER_STREAM_HEADER, header_part.as_mut_ptr(), header_part.len() as u32),
                    secbuf(SECBUFFER_DATA, data_part.as_mut_ptr(), data_part.len() as u32),
                    secbuf(SECBUFFER_STREAM_TRAILER, trailer_part.as_mut_ptr(), trailer_part.len() as u32),
                    secbuf_null(SECBUFFER_EMPTY),
                ];
                let mut desc = secbuf_desc(&mut bufs);
                let status = unsafe { EncryptMessage(&mut st.ctx, 0, &mut desc, 0) };
                if status != SEC_E_OK {
                    st.failed = true;
                    return Err(std::io::Error::new(std::io::ErrorKind::Other, format!("tls_encrypt_{:08x}", status as u32)));
                }
                let total = bufs[0].cb_buffer as usize + bufs[1].cb_buffer as usize + bufs[2].cb_buffer as usize;
                if total > buf.len() {
                    st.failed = true;
                    return Err(std::io::Error::new(std::io::ErrorKind::Other, "tls_encrypt_len"));
                }
                self.tcp.write_all_raw(&buf[..total])?;
            }
            off += chunk_len;
        }
        Ok(())
    }

    fn read_plain(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if !st.plain.is_empty() {
                    let n = st.plain.len().min(out.len());
                    for b in out.iter_mut().take(n) {
                        *b = st.plain.pop_front().unwrap_or(0);
                    }
                    return Ok(n);
                }
                if st.eof {
                    return Ok(0);
                }
                if st.failed {
                    return Err(std::io::Error::new(std::io::ErrorKind::Other, "tls_failed"));
                }
                if !st.raw.is_empty() {
                    let mut raw = std::mem::take(&mut st.raw);
                    let mut plain = std::mem::take(&mut st.plain);
                    let step = decrypt_step(&mut st.ctx, &mut raw, &mut plain);
                    st.raw = raw;
                    st.plain = plain;
                    match step {
                        Ok(DecryptStep::Progress) => continue,
                        Ok(DecryptStep::Eof) => {
                            st.eof = true;
                            continue;
                        }
                        Ok(DecryptStep::Renegotiate) => {
                            let res = tls_renegotiate(&self.cred, &self.target, &mut st, &mut self.tcp);
                            if let Err(e) = res {
                                st.failed = true;
                                return Err(e);
                            }
                            continue;
                        }
                        Ok(DecryptStep::Incomplete) => {
                            // Fall through and read more bytes from the socket.
                        }
                        Err(e) => {
                            st.failed = true;
                            return Err(e);
                        }
                    }
                }
            }
            let mut tmp = [0u8; 16384];
            match self.tcp.read_some(&mut tmp) {
                Ok(0) => return Ok(0),
                Ok(n) => {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.raw.extend_from_slice(&tmp[..n]);
                }
                Err(e) => return Err(e),
            }
        }
    }
}

// ===================== proxies =====================

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProxyKind {
    Http,
    Https,
    Socks5,
}

#[derive(Clone, Debug)]
pub struct ProxyCfg {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub pass: Option<String>,
}

pub fn parse_proxy(s: &str) -> Option<ProxyCfg> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let (scheme, rest) = s.split_once("://").unwrap_or(("http", s));
    let kind = match scheme.to_ascii_lowercase().as_str() {
        "socks5" | "socks5h" | "socks" => ProxyKind::Socks5,
        "http" => ProxyKind::Http,
        "https" => ProxyKind::Https,
        _ => return None,
    };
    let (userinfo, hostport) = match rest.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, rest),
    };
    let default_port = match kind {
        ProxyKind::Http => 8080,
        ProxyKind::Https => 443,
        ProxyKind::Socks5 => 1080,
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h.trim_matches(['[', ']']).to_string(), p.parse::<u16>().ok()?),
        None => (hostport.to_string(), default_port),
    };
    let (user, pass) = match userinfo {
        Some(u) => match u.split_once(':') {
            Some((a, b)) => (Some(a.to_string()), Some(b.to_string())),
            None => (Some(u.to_string()), None),
        },
        None => (None, None),
    };
    Some(ProxyCfg { kind, host, port, user, pass })
}

fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(T[(b[0] >> 2) as usize] as char);
        out.push(T[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { T[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(b[2] & 63) as usize] as char } else { '=' });
    }
    out
}

fn proxy_connect_request(proxy: &ProxyCfg, host: &str, port: u16) -> String {
    let mut req = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\nProxy-Connection: keep-alive\r\n");
    if let Some(user) = &proxy.user {
        let cred = format!("{}:{}", user, proxy.pass.as_deref().unwrap_or(""));
        req.push_str(&format!("Proxy-Authorization: Basic {}\r\n", base64_encode(cred.as_bytes())));
    }
    req.push_str("\r\n");
    req
}

fn proxy_connect_code(resp: &[u8]) -> u16 {
    let text = String::from_utf8_lossy(resp);
    let first = text.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let _ = parts.next();
    parts.next().and_then(|s| s.parse::<u16>().ok()).unwrap_or(0)
}

fn proxy_tunnel(proxy: &ProxyCfg, host: &str, port: u16, timeout: Duration) -> Result<RawStream, NetError> {
    let mut stream = tcp_connect_direct(&proxy.host, proxy.port, timeout, false)?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let map = |e: std::io::Error| {
        let mut ne = NetError::from(e);
        ne.stage = Stage::TcpConnect;
        if ne.kind == ErrKind::ReadTimeout { ne.kind = ErrKind::ConnectTimeout; }
        ne
    };
    match proxy.kind {
        ProxyKind::Http => {
            let req = proxy_connect_request(proxy, host, port);
            stream.write_all(req.as_bytes()).map_err(map)?;
            let resp = read_http_headers(&mut stream, 4096).map_err(map)?;
            if proxy_connect_code(&resp) != 200 {
                return Err(NetError::new(ErrKind::Proxy, Stage::TcpConnect, "proxy CONNECT failed"));
            }
            Ok(RawStream::Tcp(stream))
        }
        ProxyKind::Https => {
            let tls = TlsStream::connect(RawStream::Tcp(stream), &TlsOpts::secure(&proxy.host), timeout)?;
            let mut raw = RawStream::Outer(Box::new(tls));
            let req = proxy_connect_request(proxy, host, port);
            raw.write_all_raw(req.as_bytes()).map_err(|e| io_to_net_stage(e, Stage::TcpConnect))?;
            let mut resp = Vec::new();
            let mut tmp = [0u8; 512];
            loop {
                let n = raw.read_some(&mut tmp).map_err(|e| io_to_net_stage(e, Stage::TcpConnect))?;
                if n == 0 {
                    break;
                }
                resp.extend_from_slice(&tmp[..n]);
                if resp.windows(4).any(|w| w == b"\r\n\r\n") || resp.len() >= 4096 {
                    break;
                }
            }
            if proxy_connect_code(&resp) != 200 {
                return Err(NetError::new(ErrKind::Proxy, Stage::TcpConnect, "proxy CONNECT failed"));
            }
            Ok(raw)
        }
        ProxyKind::Socks5 => {
            let has_auth = proxy.user.is_some();
            let methods: &[u8] = if has_auth { &[0, 2] } else { &[0] };
            let mut greet = vec![5u8, methods.len() as u8];
            greet.extend_from_slice(methods);
            stream.write_all(&greet).map_err(map)?;
            let mut r = [0u8; 2];
            stream.read_exact(&mut r).map_err(map)?;
            if r[0] != 5 {
                return Err(NetError::new(ErrKind::Proxy, Stage::TcpConnect, "SOCKS5 greeting failed"));
            }
            if r[1] == 2 {
                let user = proxy.user.clone().unwrap_or_default();
                let pass = proxy.pass.clone().unwrap_or_default();
                let mut auth = vec![1u8, user.len() as u8];
                auth.extend_from_slice(user.as_bytes());
                auth.push(pass.len() as u8);
                auth.extend_from_slice(pass.as_bytes());
                stream.write_all(&auth).map_err(map)?;
                let mut ar = [0u8; 2];
                stream.read_exact(&mut ar).map_err(map)?;
                if ar[1] != 0 {
                    return Err(NetError::new(ErrKind::Proxy, Stage::TcpConnect, "SOCKS5 auth failed"));
                }
            } else if r[1] != 0 {
                return Err(NetError::new(ErrKind::Proxy, Stage::TcpConnect, "SOCKS5 method rejected"));
            }
            let mut req = vec![5u8, 1, 0];
            if let Ok(ip) = host.parse::<Ipv4Addr>() {
                req.push(1);
                req.extend_from_slice(&ip.octets());
            } else if let Ok(ip) = host.parse::<Ipv6Addr>() {
                req.push(4);
                req.extend_from_slice(&ip.octets());
            } else {
                req.push(3);
                req.push(host.len().min(255) as u8);
                req.extend_from_slice(host.as_bytes());
            }
            req.extend_from_slice(&port.to_be_bytes());
            stream.write_all(&req).map_err(map)?;
            let mut head = [0u8; 4];
            stream.read_exact(&mut head).map_err(map)?;
            if head[0] != 5 || head[1] != 0 {
                return Err(NetError::new(ErrKind::Proxy, Stage::TcpConnect, "SOCKS5 CONNECT failed"));
            }
            match head[3] {
                1 => { let mut b = [0u8; 4]; stream.read_exact(&mut b).map_err(map)?; }
                4 => { let mut b = [0u8; 16]; stream.read_exact(&mut b).map_err(map)?; }
                3 => {
                    let mut l = [0u8; 1];
                    stream.read_exact(&mut l).map_err(map)?;
                    let mut b = vec![0u8; l[0] as usize];
                    stream.read_exact(&mut b).map_err(map)?;
                }
                _ => return Err(NetError::new(ErrKind::Proxy, Stage::TcpConnect, "SOCKS5 bad address type")),
            }
            let mut p = [0u8; 2];
            stream.read_exact(&mut p).map_err(map)?;
            Ok(RawStream::Tcp(stream))
        }
    }
}

fn io_to_net_stage(e: std::io::Error, stage: Stage) -> NetError {
    let mut ne = io_to_net(e, stage);
    if ne.stage == Stage::Init { ne.stage = stage; }
    ne
}

fn read_http_headers(stream: &mut TcpStream, max: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 512];
    while buf.len() < max {
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    Ok(buf)
}

/// DNS-over-UDP query tunneled through a SOCKS5 proxy (RFC 1928/1929).
/// Returns the raw DNS payload (without the SOCKS5 UDP header).
pub fn socks5_udp_query(
    proxy: &ProxyCfg,
    target_addr: &str,
    target_port: u16,
    payload: &[u8],
    timeout: Duration,
) -> Result<Vec<u8>, NetError> {
    let mut stream = tcp_connect_direct(&proxy.host, proxy.port, timeout, false)?;
    let _ = stream.set_read_timeout(Some(timeout.max(Duration::from_secs(5))));
    let _ = stream.set_write_timeout(Some(timeout.max(Duration::from_secs(5))));
    let map = |e: std::io::Error| {
        let mut ne = NetError::from(e);
        ne.stage = Stage::TcpConnect;
        ne
    };
    let has_auth = proxy.user.is_some();
    let methods: &[u8] = if has_auth { &[0, 2] } else { &[0] };
    let mut greet = vec![5u8, methods.len() as u8];
    greet.extend_from_slice(methods);
    stream.write_all(&greet).map_err(map)?;
    let mut r = [0u8; 2];
    stream.read_exact(&mut r).map_err(map)?;
    if r[0] != 5 || r[1] == 0xFF {
        return Err(NetError::new(ErrKind::Proxy, Stage::TcpConnect, "SOCKS5 greeting failed"));
    }
    if r[1] == 2 {
        let user = proxy.user.clone().unwrap_or_default();
        let pass = proxy.pass.clone().unwrap_or_default();
        let mut auth = vec![1u8, user.len() as u8];
        auth.extend_from_slice(user.as_bytes());
        auth.push(pass.len() as u8);
        auth.extend_from_slice(pass.as_bytes());
        stream.write_all(&auth).map_err(map)?;
        let mut ar = [0u8; 2];
        stream.read_exact(&mut ar).map_err(map)?;
        if ar[1] != 0 {
            return Err(NetError::new(ErrKind::Proxy, Stage::TcpConnect, "SOCKS5 auth failed"));
        }
    }
    // UDP ASSOCIATE with 0.0.0.0:0
    stream.write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0]).map_err(map)?;
    let mut hdr = [0u8; 4];
    stream.read_exact(&mut hdr).map_err(map)?;
    if hdr[0] != 5 || hdr[1] != 0 {
        return Err(NetError::new(ErrKind::Proxy, Stage::TcpConnect, "SOCKS5 UDP ASSOCIATE failed"));
    }
    let relay_host = match hdr[3] {
        1 => {
            let mut b = [0u8; 4];
            stream.read_exact(&mut b).map_err(map)?;
            Ipv4Addr::from(b).to_string()
        }
        4 => {
            let mut b = [0u8; 16];
            stream.read_exact(&mut b).map_err(map)?;
            Ipv6Addr::from(b).to_string()
        }
        3 => {
            let mut l = [0u8; 1];
            stream.read_exact(&mut l).map_err(map)?;
            let mut b = vec![0u8; l[0] as usize];
            stream.read_exact(&mut b).map_err(map)?;
            String::from_utf8_lossy(&b).to_string()
        }
        _ => return Err(NetError::new(ErrKind::Proxy, Stage::TcpConnect, "SOCKS5 bad relay address")),
    };
    let mut rp = [0u8; 2];
    stream.read_exact(&mut rp).map_err(map)?;
    let relay_port = u16::from_be_bytes(rp);
    let relay_host = if relay_host == "0.0.0.0" || relay_host == "::" { proxy.host.clone() } else { relay_host };
    let relay_addr: SocketAddr = format!("{}:{}", if relay_host.contains(':') && !relay_host.starts_with('[') { format!("[{relay_host}]") } else { relay_host }, relay_port)
        .to_socket_addrs()
        .map_err(|_| NetError::new(ErrKind::Proxy, Stage::TcpConnect, "SOCKS5 relay resolve failed"))?
        .next()
        .ok_or_else(|| NetError::new(ErrKind::Proxy, Stage::TcpConnect, "SOCKS5 relay resolve failed"))?;
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").map_err(|e| NetError::new(ErrKind::Other, Stage::Init, e.to_string()))?;
    sock.set_read_timeout(Some(timeout)).map_err(|e| NetError::new(ErrKind::Other, Stage::Init, e.to_string()))?;
    sock.connect(relay_addr).map_err(|e| NetError::new(ErrKind::Other, Stage::Init, e.to_string()))?;
    let mut datagram = vec![0u8, 0, 0];
    if let Ok(ip) = target_addr.parse::<Ipv4Addr>() {
        datagram.push(1);
        datagram.extend_from_slice(&ip.octets());
    } else if let Ok(ip) = target_addr.parse::<Ipv6Addr>() {
        datagram.push(4);
        datagram.extend_from_slice(&ip.octets());
    } else {
        datagram.push(3);
        datagram.push(target_addr.len().min(255) as u8);
        datagram.extend_from_slice(target_addr.as_bytes());
    }
    datagram.extend_from_slice(&target_port.to_be_bytes());
    datagram.extend_from_slice(payload);
    sock.send(&datagram).map_err(|e| NetError::new(ErrKind::Other, Stage::Init, e.to_string()))?;
    let mut buf = vec![0u8; 4096];
    let n = sock.recv(&mut buf).map_err(|e| {
        let mut ne = NetError::from(e);
        if ne.kind == ErrKind::ReadTimeout { ne.kind = ErrKind::ConnectTimeout; }
        ne
    })?;
    buf.truncate(n);
    if buf.len() < 4 || buf[2] != 0 {
        return Err(NetError::new(ErrKind::Other, Stage::Init, "bad SOCKS5 UDP datagram"));
    }
    let mut off = 4usize;
    match buf[3] {
        1 => off += 4,
        4 => off += 16,
        3 => {
            if off >= buf.len() { return Err(NetError::new(ErrKind::Other, Stage::Init, "bad SOCKS5 UDP datagram")); }
            off += 1 + buf[off] as usize;
        }
        _ => return Err(NetError::new(ErrKind::Other, Stage::Init, "bad SOCKS5 UDP address type")),
    }
    off += 2;
    if off > buf.len() {
        return Err(NetError::new(ErrKind::Other, Stage::Init, "bad SOCKS5 UDP datagram"));
    }
    Ok(buf[off..].to_vec())
}

// ===================== addressing / URLs / pinning =====================

/// Strict family resolution for system DNS (`getaddrinfo` with AF_INET or
/// AF_INET6 equivalent): fails when the host has no address of that family.
pub fn resolve_family(host: &str, port: u16, ipv6: bool) -> Result<IpAddr, NetError> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        if ip.is_ipv6() == ipv6 {
            return Ok(ip);
        }
        return Err(NetError::new(ErrKind::Dns, Stage::TcpConnect, "address family mismatch"));
    }
    let target = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut last_not_found = false;
    for attempt in 0..2 {
        match target.to_socket_addrs() {
            Ok(iter) => {
                let all: Vec<SocketAddr> = iter.collect();
                if let Some(a) = all.iter().find(|a| if ipv6 { a.is_ipv6() } else { a.is_ipv4() }) {
                    return Ok(a.ip());
                }
                last_not_found = true;
            }
            Err(e) => {
                let msg = e.to_string().to_lowercase();
                last_not_found = msg.contains("11001")
                    || msg.contains("no such host")
                    || msg.contains("not known")
                    || msg.contains("name or service");
            }
        }
        if attempt == 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    if last_not_found {
        Err(NetError::new(ErrKind::DnsNotFound, Stage::TcpConnect, "domain not found"))
    } else {
        Err(NetError::new(ErrKind::Dns, Stage::TcpConnect, "DNS error"))
    }
}

fn resolve_any(host: &str, port: u16, prefer_ipv6: bool) -> Result<SocketAddr, NetError> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    let target = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let iter = target.to_socket_addrs().map_err(|e| {
        let msg = e.to_string().to_lowercase();
        if msg.contains("11001") || msg.contains("not known") || msg.contains("no such host") {
            NetError::new(ErrKind::DnsNotFound, Stage::TcpConnect, "domain not found")
        } else {
            NetError::new(ErrKind::Dns, Stage::TcpConnect, "DNS error")
        }
    })?;
    let all: Vec<SocketAddr> = iter.collect();
    all.iter()
        .find(|a| if prefer_ipv6 { a.is_ipv6() } else { a.is_ipv4() })
        .or_else(|| all.first())
        .copied()
        .ok_or_else(|| NetError::new(ErrKind::DnsNotFound, Stage::TcpConnect, "domain not found"))
}

fn tcp_connect_direct(host: &str, port: u16, timeout: Duration, ipv6: bool) -> Result<TcpStream, NetError> {
    let addr = resolve_any(host, port, ipv6)?;
    match TcpStream::connect_timeout(&addr, timeout) {
        Ok(s) => {
            let _ = s.set_nodelay(true);
            Ok(s)
        }
        Err(e) => {
            let mut ne = NetError::from(e);
            ne.stage = Stage::TcpConnect;
            if ne.kind == ErrKind::ReadTimeout {
                ne.kind = ErrKind::ConnectTimeout;
            }
            Err(ne)
        }
    }
}

#[derive(Clone, Debug)]
pub struct Url {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
}

pub fn parse_url(url: &str) -> Option<Url> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !h.ends_with(']') => {
            (h.trim_matches(['[', ']']).to_string(), p.parse::<u16>().ok()?)
        }
        _ => (authority.trim_matches(['[', ']']).to_string(), if scheme == "http" { 80 } else { 443 }),
    };
    Some(Url { scheme, host, port, path: path.to_string() })
}

fn replace_url_host(url: &str, ip: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let port = authority.rsplit_once(':').and_then(|(_, p)| {
        if p.chars().all(|c| c.is_ascii_digit()) { p.parse::<u16>().ok() } else { None }
    });
    let host_txt = if ip.contains(':') { format!("[{ip}]") } else { ip.to_string() };
    match port {
        Some(p) => format!("{scheme}://{host_txt}:{p}{path}"),
        None => format!("{scheme}://{host_txt}{path}"),
    }
}

fn pin_cache() -> &'static Mutex<HashMap<String, (Instant, (String, Option<String>))>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, (String, Option<String>))>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Pins a URL host to an IP of the selected family (unless a proxy is used).
/// Returns `(url_with_pinned_ip, original_host_for_host_header_and_sni)`.
pub fn pin_host(url: &str, ipv6: bool, has_proxy: bool) -> (String, Option<String>) {
    let ttl = Duration::from_secs_f64(config::f("PIN_CACHE_TTL", 3600.0).max(1.0));
    let max_entries = config::u("PIN_CACHE_MAX", 256).max(1);
    let now = Instant::now();
    if let Ok(cache) = pin_cache().lock() {
        if let Some((t, res)) = cache.get(url) {
            if now.duration_since(*t) < ttl {
                return res.clone();
            }
        }
        drop(cache);
        let mut result = (url.to_string(), None);
        let mut should_cache = true;
        if !has_proxy {
            if let Some(u) = parse_url(url) {
                if u.host.parse::<IpAddr>().is_err() {
                    match resolve_family(&u.host, u.port, ipv6) {
                        Ok(ip) => {
                            result = (replace_url_host(url, &ip.to_string()), Some(u.host));
                        }
                        Err(_) => should_cache = false,
                    }
                }
            }
        }
        if should_cache {
            if let Ok(mut cache) = pin_cache().lock() {
                if cache.len() >= max_entries {
                    if let Some(k) = cache.keys().next().cloned() {
                        cache.remove(&k);
                    }
                }
                cache.insert(url.to_string(), (now, result.clone()));
            }
        }
        return result;
    }
    (url.to_string(), None)
}

// ===================== connections =====================

pub struct Conn {
    pub raw: RawStream,
    pub buf: Vec<u8>,
    pub read_timeout: Duration,
    pub write_timeout: Duration,
}

impl Conn {
    pub fn set_read_timeout(&mut self, d: Duration) {
        self.read_timeout = d;
        let _ = self.raw.set_read_timeout(Some(d));
    }
    pub fn set_write_timeout(&mut self, d: Duration) {
        self.write_timeout = d;
        let _ = self.raw.set_write_timeout(Some(d));
    }
    pub fn write_all(&mut self, data: &[u8]) -> Result<(), NetError> {
        self.raw.write_all_raw(data).map_err(|e| {
            let mut ne = io_to_net(e, Stage::SendingData);
            ne.stage = Stage::SendingData;
            ne
        })
    }
    /// Reads more bytes into `buf`; returns false on EOF.
    pub fn fill(&mut self) -> Result<bool, NetError> {
        let mut tmp = [0u8; 16384];
        let n = self.raw.read_some(&mut tmp).map_err(|e| {
            let mut ne = io_to_net(e, Stage::ReadingData);
            ne.stage = Stage::ReadingData;
            ne
        })?;
        if n == 0 {
            return Ok(false);
        }
        self.buf.extend_from_slice(&tmp[..n]);
        Ok(true)
    }
    pub fn read_headers(&mut self, max: usize) -> Result<Vec<u8>, NetError> {
        loop {
            if let Some(pos) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let end = pos + 4;
                let out: Vec<u8> = self.buf.drain(..end).collect();
                return Ok(out);
            }
            if self.buf.len() > max {
                return Err(NetError::new(ErrKind::Other, Stage::ReadingData, "response headers too large"));
            }
            if !self.fill()? {
                return Err(NetError::new(ErrKind::Eof, Stage::ReadingData, "connection closed before response headers"));
            }
        }
    }
    /// Reads up to `out.len()` payload bytes (from buffer or socket); 0 = EOF.
    pub fn read_payload(&mut self, out: &mut [u8]) -> Result<usize, NetError> {
        if self.buf.is_empty() {
            if !self.fill()? {
                return Ok(0);
            }
        }
        let n = self.buf.len().min(out.len());
        out[..n].copy_from_slice(&self.buf[..n]);
        self.buf.drain(..n);
        Ok(n)
    }
}

pub fn open_conn(
    connect_host: &str,
    port: u16,
    tls: Option<&TlsOpts>,
    proxy: Option<&ProxyCfg>,
    ipv6: bool,
    connect_timeout: Duration,
    read_timeout: Duration,
) -> Result<Conn, NetError> {
    let raw_base = if let Some(p) = proxy {
        proxy_tunnel(p, connect_host, port, connect_timeout)?
    } else {
        RawStream::Tcp(tcp_connect_direct(connect_host, port, connect_timeout, ipv6)?)
    };
    let raw = if let Some(opts) = tls {
        RawStream::Outer(Box::new(TlsStream::connect(raw_base, opts, connect_timeout)?))
    } else {
        raw_base
    };
    let _ = raw.set_read_timeout(Some(read_timeout));
    let _ = raw.set_write_timeout(Some(connect_timeout));
    Ok(Conn {
        raw,
        buf: Vec::new(),
        read_timeout,
        write_timeout: connect_timeout,
    })
}

// ===================== HTTP/1.1 =====================

#[derive(Clone, Debug, Default)]
pub struct HttpResp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub body_bytes: usize,
}

impl HttpResp {
    pub fn header(&self, name: &str) -> Option<&str> {
        let n = name.to_ascii_lowercase();
        self.headers.iter().find(|(k, _)| *k == n).map(|(_, v)| v.as_str())
    }
}

fn parse_http_head(head: &[u8]) -> Result<(u16, Vec<(String, String)>), NetError> {
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let proto = parts.next().unwrap_or("");
    if !proto.starts_with("HTTP/") {
        return Err(NetError::new(ErrKind::Other, Stage::ReadingData, "invalid HTTP response"));
    }
    let status = parts.next().and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    Ok((status, headers))
}

/// Sends one HTTP/1.1 request and reads the response. When `collect_body` is
/// false (or `is_head`), only the status line and headers are read.
pub fn http_send_recv(
    conn: &mut Conn,
    request: &[u8],
    max_body: usize,
    collect_body: bool,
    is_head: bool,
) -> Result<HttpResp, NetError> {
    conn.write_all(request)?;
    let head = conn.read_headers(64 * 1024)?;
    let (status, headers) = parse_http_head(&head)?;
    let mut resp = HttpResp { status, headers, body: Vec::new(), body_bytes: 0 };
    if !collect_body || is_head {
        return Ok(resp);
    }
    let chunked = resp
        .header("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);
    if chunked {
        // Chunked transfer encoding.
        loop {
            let line = loop {
                if let Some(pos) = conn.buf.windows(2).position(|w| w == b"\r\n") {
                    let line: Vec<u8> = conn.buf.drain(..pos + 2).collect();
                    break String::from_utf8_lossy(&line[..pos]).to_string();
                }
                if !conn.fill()? {
                    return Err(NetError::new(ErrKind::Eof, Stage::ReadingData, "EOF in chunked body"));
                }
            };
            let size = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
            if size == 0 {
                // Consume optional trailers up to the final empty line.
                loop {
                    if let Some(pos) = conn.buf.windows(2).position(|w| w == b"\r\n") {
                        let line_len = pos + 2;
                        conn.buf.drain(..line_len);
                        if pos == 0 {
                            break;
                        }
                    } else if !conn.fill()? {
                        break;
                    }
                }
                break;
            }
            let mut remaining = size;
            while remaining > 0 {
                if conn.buf.is_empty() && !conn.fill()? {
                    return Err(NetError::new(ErrKind::Eof, Stage::ReadingData, "EOF in chunk"));
                }
                let n = remaining.min(conn.buf.len());
                if resp.body.len() < max_body {
                    let take = n.min(max_body - resp.body.len());
                    resp.body.extend_from_slice(&conn.buf[..take]);
                }
                conn.buf.drain(..n);
                resp.body_bytes += n;
                remaining -= n;
            }
            // Trailing CRLF after chunk data.
            while conn.buf.len() < 2 {
                if !conn.fill()? {
                    break;
                }
            }
            if conn.buf.starts_with(b"\r\n") {
                conn.buf.drain(..2);
            }
            if resp.body_bytes >= max_body {
                break;
            }
        }
        return Ok(resp);
    }
    let content_length = resp.header("content-length").and_then(|v| v.trim().parse::<usize>().ok());
    let mut tmp = [0u8; 16384];
    loop {
        if let Some(cl) = content_length {
            if resp.body_bytes >= cl {
                break;
            }
        }
        if resp.body_bytes >= max_body {
            break;
        }
        let want = match content_length {
            Some(cl) => (cl - resp.body_bytes).min(tmp.len()),
            None => tmp.len(),
        };
        let n = conn.read_payload(&mut tmp[..want])?;
        if n == 0 {
            break;
        }
        resp.body_bytes += n;
        let take = n.min(max_body.saturating_sub(resp.body.len()));
        resp.body.extend_from_slice(&tmp[..take]);
    }
    Ok(resp)
}

/// Minimal one-shot HTTPS GET used for simple text lookups (public IP, Cymru).
pub fn https_get_text(url: &str, timeout: Duration, proxy: Option<&ProxyCfg>, ipv6: bool, pin: bool) -> Result<String, NetError> {
    let (req_url, ehost) = if pin {
        pin_host(url, ipv6, proxy.is_some())
    } else {
        (url.to_string(), None)
    };
    let Some(u) = parse_url(&req_url) else {
        return Err(NetError::new(ErrKind::Other, Stage::Init, "bad url"));
    };
    let is_https = u.scheme == "https";
    let connect_host = if proxy.is_some() {
        parse_url(url).map(|o| o.host).unwrap_or_else(|| u.host.clone())
    } else {
        u.host.clone()
    };
    let sni = ehost.clone().unwrap_or_else(|| parse_url(url).map(|o| o.host).unwrap_or_else(|| u.host.clone()));
    let tls_opts = if is_https { Some(TlsOpts::secure(&sni)) } else { None };
    let mut conn = open_conn(&connect_host, u.port, tls_opts.as_ref(), proxy, ipv6, timeout, timeout)?;
    let host_header = ehost.clone().unwrap_or_else(|| {
        let o = parse_url(url).unwrap();
        if (o.scheme == "https" && o.port == 443) || (o.scheme == "http" && o.port == 80) {
            o.host
        } else {
            format!("{}:{}", o.host, o.port)
        }
    });
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: {}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
        u.path, config::USER_AGENT
    );
    let resp = http_send_recv(&mut conn, req.as_bytes(), 4 * 1024 * 1024, true, false)?;
    if resp.status != 200 {
        return Err(NetError::new(ErrKind::Other, Stage::ReadingData, format!("HTTP {}", resp.status)));
    }
    Ok(String::from_utf8_lossy(&resp.body).to_string())
}

/// One-shot HTTPS POST of a DNS wire message (application/dns-message).
/// Returns `(status, body)`. Certificate validation is enabled (like httpx).
pub fn doh_post(
    url: &str,
    payload: &[u8],
    timeout: Duration,
    proxy: Option<&ProxyCfg>,
    ipv6: bool,
    insecure: bool,
) -> Result<HttpResp, NetError> {
    let (req_url, ehost) = pin_host(url, ipv6, proxy.is_some());
    let Some(u) = parse_url(&req_url) else {
        return Err(NetError::new(ErrKind::Other, Stage::Init, "bad DoH url"));
    };
    let orig = parse_url(url).ok_or_else(|| NetError::new(ErrKind::Other, Stage::Init, "bad DoH url"))?;
    let connect_host = if proxy.is_some() { orig.host.clone() } else { u.host.clone() };
    let sni = ehost.clone().unwrap_or_else(|| orig.host.clone());
    let tls_opts = TlsOpts { sni: sni.clone(), insecure, mode: TlsMode::Any };
    let mut conn = open_conn(&connect_host, u.port, Some(&tls_opts), proxy, ipv6, timeout, timeout)?;
    let host_header = if ehost.is_some() { sni.clone() } else { orig.host.clone() };
    let mut req = Vec::new();
    req.extend_from_slice(
        format!(
            "POST {} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: {}\r\nContent-Type: application/dns-message\r\nAccept: application/dns-message\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            u.path,
            config::USER_AGENT,
            payload.len()
        )
        .as_bytes(),
    );
    req.extend_from_slice(payload);
    http_send_recv(&mut conn, &req, 1024 * 1024, true, false)
}

/// One-shot HTTPS GET with query (used for DoH GET fallback / JSON APIs).
pub fn doh_get(url: &str, full_path_with_query: &str, timeout: Duration, proxy: Option<&ProxyCfg>, ipv6: bool, insecure: bool) -> Result<HttpResp, NetError> {
    let (req_url, ehost) = pin_host(url, ipv6, proxy.is_some());
    let Some(u) = parse_url(&req_url) else {
        return Err(NetError::new(ErrKind::Other, Stage::Init, "bad DoH url"));
    };
    let orig = parse_url(url).ok_or_else(|| NetError::new(ErrKind::Other, Stage::Init, "bad DoH url"))?;
    let connect_host = if proxy.is_some() { orig.host.clone() } else { u.host.clone() };
    let sni = ehost.clone().unwrap_or_else(|| orig.host.clone());
    let tls_opts = TlsOpts { sni: sni.clone(), insecure, mode: TlsMode::Any };
    let mut conn = open_conn(&connect_host, u.port, Some(&tls_opts), proxy, ipv6, timeout, timeout)?;
    let host_header = if ehost.is_some() { sni.clone() } else { orig.host.clone() };
    let req = format!(
        "GET {full_path_with_query} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: {}\r\nAccept: application/dns-message\r\nConnection: close\r\n\r\n",
        config::USER_AGENT
    );
    http_send_recv(&mut conn, req.as_bytes(), 1024 * 1024, true, false)
}
