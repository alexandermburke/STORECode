//! One phone, one live TLS socket at a time. Only the Mac menu can start pairing.
//! Framing: a big-endian u32 length followed by that many bytes of JSON.
use super::{Action, Call, Request};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rustls::{pki_types::PrivatePkcs8KeyDer, ServerConfig, ServerConnection, StreamOwned};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

const PAIR_WINDOW: Duration = Duration::from_secs(180);
const REQUEST_LIMIT: usize = 8 * 1024 * 1024;
const RESPONSE_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Default)]
struct Control {
    stopped: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
}

pub struct Host {
    control: Arc<Control>,
    pub paired: Arc<AtomicBool>,
}

impl Drop for Host {
    fn drop(&mut self) {
        self.control.stopped.store(true, Ordering::Release);
        if let Ok(socket) = self.control.socket.lock() {
            if let Some(socket) = socket.as_ref() {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
    }
}

pub fn local_address() -> Result<Ipv4Addr> {
    let mut interfaces = if_addrs::get_if_addrs()?;
    interfaces.sort_by_key(|i| (i.name != "en0", !i.name.starts_with("en")));
    interfaces
        .into_iter()
        .find_map(|iface| match iface.ip() {
            IpAddr::V4(ip) if ip.is_private() && iface.name.starts_with("en") => Some(ip),
            _ => None,
        })
        .context("Connect your Mac to a private Wi-Fi or Ethernet network.")
}

pub fn start(ip: Ipv4Addr, calls: async_channel::Sender<Call>) -> Result<(Host, String)> {
    ensure!(
        ip.is_private() || ip.is_loopback(),
        "Choose a local address"
    );
    let listener = TcpListener::bind((ip, 0))?;
    listener.set_nonblocking(true)?;
    let cert = rcgen::generate_simple_self_signed(vec![ip.to_string()])?;
    let fingerprint = URL_SAFE_NO_PAD.encode(Sha256::digest(cert.cert.der().as_ref()));
    let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
    // Use the same ring backend as the macOS snapshot store and rcgen.
    #[allow(
        deprecated,
        reason = "ring supports the TLS 1.3 suites used by Network.framework"
    )]
    let provider = rustls::crypto::ring::default_provider();
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert.cert.der().clone()], key.into())?;
    let token = secret()?;
    let resume = secret()?;
    let code = format!(
        "store1 {ip} {} {fingerprint} {token}",
        listener.local_addr()?.port()
    );
    let control = Arc::new(Control::default());
    let paired = Arc::new(AtomicBool::new(false));
    let host = Host {
        control: control.clone(),
        paired: paired.clone(),
    };
    std::thread::Builder::new()
        .name("iphone-link".into())
        .spawn(move || {
            let deadline = Instant::now() + PAIR_WINDOW;
            let config = Arc::new(config);
            let mut credential = Credential::Pair { token, deadline };
            while !control.stopped.load(Ordering::Acquire) && !credential.expired() {
                let socket = match listener.accept() {
                    Ok((socket, _)) => socket,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                    Err(_) => break,
                };
                let Ok(conn) = ServerConnection::new(config.clone()) else {
                    break;
                };
                let Ok(clone) = socket.try_clone() else {
                    continue;
                };
                *control.socket.lock().unwrap() = Some(clone);
                let mut stream = StreamOwned::new(conn, socket);
                if let Ok(resumable) = authenticate(&mut stream, &credential, &resume) {
                    paired.store(true, Ordering::Release);
                    // Consume the copied code permanently. Only the credential delivered
                    // over the pinned TLS stream can open another connection.
                    if matches!(credential, Credential::Pair { .. }) {
                        credential = Credential::Resume(resume.clone());
                    }
                    let result = serve(&mut stream, &control, &calls);
                    if !resumable || result.is_ok() {
                        break;
                    }
                }
                control.socket.lock().unwrap().take();
            }
        })?;
    Ok((host, code))
}

type Stream = StreamOwned<ServerConnection, TcpStream>;

fn secret() -> Result<String> {
    let mut random = [0u8; 32];
    getrandom::fill(&mut random).map_err(|_| anyhow::anyhow!("Couldn't generate a pairing key"))?;
    Ok(URL_SAFE_NO_PAD.encode(random))
}

enum Credential {
    Pair { token: String, deadline: Instant },
    Resume(String),
}

impl Credential {
    fn expired(&self) -> bool {
        matches!(self,Self::Pair { deadline, .. } if Instant::now() >= *deadline)
    }

    fn accepts(&self, hello: &Value) -> bool {
        let (field, secret) = match self {
            Self::Pair { token, .. } => ("pair", token),
            Self::Resume(token) => ("resume", token),
        };
        !self.expired()
            && hello[field].as_str().is_some_and(|candidate| {
                Sha256::digest(candidate.as_bytes()) == Sha256::digest(secret.as_bytes())
            })
    }
}

fn authenticate(stream: &mut Stream, credential: &Credential, resume: &str) -> Result<bool> {
    // Darwin passes O_NONBLOCK from the listener to accepted sockets.
    stream.sock.set_nonblocking(false)?;
    stream.sock.set_nodelay(true)?;
    stream.sock.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream
        .sock
        .set_write_timeout(Some(Duration::from_secs(10)))?;
    let hello: Value = serde_json::from_slice(&read_frame(stream, 256)?)?;
    if !credential.accepts(&hello) {
        write_frame(stream, &json!({"ok":false}))?;
        anyhow::bail!("Invalid or expired pairing");
    }
    let initial = matches!(credential, Credential::Pair { .. });
    let resumable = !initial || hello["canResume"] == true;
    if initial && resumable {
        write_frame(stream, &json!({"ok":true,"resume":resume}))?;
    } else {
        write_frame(stream, &json!({"ok":true}))?;
    }
    Ok(resumable)
}

// A clean return means explicit revocation. EOF, idle timeout, or a network
// failure only end this socket. Foreground phones send snapshots every 1.5s.
fn serve(
    stream: &mut Stream,
    control: &Control,
    calls: &async_channel::Sender<Call>,
) -> Result<()> {
    // Bound the wait for a half-open socket when Wi-Fi disappears during sleep.
    stream.sock.set_read_timeout(Some(Duration::from_secs(8)))?;
    while !control.stopped.load(Ordering::Acquire) {
        let request: Request = serde_json::from_slice(&read_frame(stream, REQUEST_LIMIT)?)?;
        if matches!(request.action, Action::Unpair) {
            let _ = write_frame(stream, &json!({"ok":true}));
            return Ok(());
        }
        let (reply, rx) = mpsc::sync_channel(1);
        calls
            .try_send(Call { request, reply })
            .map_err(|_| anyhow::anyhow!("Link closed"))?;
        let work = rx.recv_timeout(Duration::from_secs(15))?;
        ensure!(!control.stopped.load(Ordering::Acquire), "Access revoked");
        let response = match work.and_then(|run| run()) {
            Ok(data) => json!({"ok":true,"data":data}),
            Err(e) => json!({"ok":false,"error":format!("{e:#}")}),
        };
        write_frame(stream, &response)?;
    }
    Ok(())
}

fn read_frame(reader: &mut impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut prefix = [0u8; 4];
    reader.read_exact(&mut prefix)?;
    let len = u32::from_be_bytes(prefix) as usize;
    ensure!((1..=limit).contains(&len), "Invalid message length");
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn write_frame(writer: &mut impl Write, response: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec(response)?;
    if bytes.len() > RESPONSE_LIMIT {
        bytes =
            br#"{"ok":false,"error":"Response too large. Open this file on the Mac."}"#.to_vec();
    }
    writer.write_all(&(bytes.len() as u32).to_be_bytes())?;
    writer.write_all(&bytes)?;
    writer.flush()?;
    Ok(())
}

#[test]
fn frames_are_bounded_before_allocating() {
    assert!(read_frame(&mut &u32::MAX.to_be_bytes()[..], REQUEST_LIMIT).is_err());
    assert!(read_frame(&mut &[0, 0, 0, 1][..], REQUEST_LIMIT).is_err());
    let mut out = vec![];
    write_frame(&mut out, &json!({"ok":true})).unwrap();
    assert_eq!(
        read_frame(&mut out.as_slice(), 256).unwrap(),
        br#"{"ok":true}"#
    );
}
