//! One phone, one live TLS socket at a time. Remote access requires explicit desktop approval.
//! Framing: a big-endian u32 length followed by that many bytes of JSON.
use super::{Action, Call, Request};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rustls::{
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    ServerConfig, ServerConnection, StreamOwned,
};
use serde::{Deserialize, Serialize};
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
use store_code_git::pairing::PairingStore;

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
    pub invitation: Option<super::Invitation>,
    pub ip: Ipv4Addr,
    store: Option<Arc<PairingStore>>,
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

/// Offer each active private interface. Windows adapter names are localized
/// and may include virtual switches, so the user selects the intended LAN.
pub fn addresses() -> Result<Vec<(String, Ipv4Addr)>> {
    let mut found = Vec::new();
    for iface in if_addrs::get_if_addrs()? {
        if let IpAddr::V4(ip) = iface.ip() {
            if ip.is_private() && iface.is_oper_up() {
                found.push((iface.name, ip));
            }
        }
    }
    found.sort_by_key(|(name, ip)| (name != "en0", !name.starts_with("en"), *ip));
    found.dedup_by_key(|(_, ip)| *ip);
    ensure!(
        !found.is_empty(),
        "Connect to a private Wi-Fi or Ethernet network."
    );
    Ok(found)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    ip: Ipv4Addr,
    port: u16,
    cert: Vec<u8>,
    key: Vec<u8>,
    resume: String,
}

impl Identity {
    fn create(ip: Ipv4Addr, port: u16) -> Result<Self> {
        let cert = rcgen::generate_simple_self_signed(vec![ip.to_string()])?;
        Ok(Self {
            ip,
            port,
            cert: cert.cert.der().to_vec(),
            key: cert.signing_key.serialize_der(),
            resume: secret()?,
        })
    }
}

impl Host {
    pub fn revoke(self) -> Result<()> {
        let store = self.store.clone();
        drop(self);
        if let Some(store) = store {
            store.forget()?;
        }
        Ok(())
    }
}

pub fn pair(ip: Ipv4Addr, calls: async_channel::Sender<Call>) -> Result<Host> {
    ensure!(ip.is_private(), "Choose a private address");
    let store = PairingStore::open()?;
    let listener = TcpListener::bind((ip, 0))?;
    let identity = Identity::create(ip, listener.local_addr()?.port())?;
    start(listener, identity, Some(store), true, calls)
}

pub fn resume(calls: async_channel::Sender<Call>) -> Result<Host> {
    let store = PairingStore::open()?;
    let identity: Identity = serde_json::from_slice(&store.load()?)?;
    ensure!(
        addresses()?.iter().any(|(_, ip)| *ip == identity.ip),
        "This network address changed. Pair again on the intended network."
    );
    let listener = TcpListener::bind((identity.ip, identity.port))
        .context("Saved port unavailable. Pair again.")?;
    start(listener, identity, Some(store), false, calls)
}

#[cfg(all(test, target_os = "macos"))]
pub(super) fn loopback(calls: async_channel::Sender<Call>) -> Result<Host> {
    let ip = Ipv4Addr::LOCALHOST;
    let listener = TcpListener::bind((ip, 0))?;
    let identity = Identity::create(ip, listener.local_addr()?.port())?;
    start(listener, identity, None, true, calls)
}

fn start(
    listener: TcpListener,
    identity: Identity,
    store: Option<PairingStore>,
    fresh: bool,
    calls: async_channel::Sender<Call>,
) -> Result<Host> {
    listener.set_nonblocking(true)?;
    let fingerprint = URL_SAFE_NO_PAD.encode(Sha256::digest(&identity.cert));
    let key = PrivatePkcs8KeyDer::from(identity.key.clone());
    // Use the same ring backend as the macOS snapshot store and rcgen.
    #[allow(
        deprecated,
        reason = "ring supports the TLS 1.3 suites used by Network.framework"
    )]
    let provider = rustls::crypto::ring::default_provider();
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(identity.cert.clone())],
            key.into(),
        )?;
    let token = secret()?;
    let invitation = if fresh {
        let code = format!(
            "store1 {} {} {fingerprint} {token}",
            identity.ip, identity.port
        );
        Some(super::Invitation::new(code)?)
    } else {
        None
    };
    let store = store.map(Arc::new);
    let control = Arc::new(Control::default());
    let paired = Arc::new(AtomicBool::new(!fresh));
    let host = Host {
        ip: identity.ip,
        invitation,
        store: store.clone(),
        control: control.clone(),
        paired: paired.clone(),
    };
    std::thread::Builder::new()
        .name("iphone-link".into())
        .spawn(move || {
            let mut attachments = Vec::new();
            let deadline = Instant::now() + PAIR_WINDOW;
            let config = Arc::new(config);
            let mut credential = if fresh {
                Credential::Pair { token, deadline }
            } else {
                Credential::Resume(identity.resume.clone())
            };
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
                if let Ok(resumable) = authenticate(
                    &mut stream,
                    &credential,
                    &identity,
                    store.as_deref(),
                    &control,
                ) {
                    paired.store(true, Ordering::Release);
                    // Consume the copied code permanently. Only the credential delivered
                    // over the pinned TLS stream can open another connection.
                    if matches!(credential, Credential::Pair { .. }) {
                        credential = Credential::Resume(identity.resume.clone());
                    }
                    let result = serve(&mut stream, &control, &calls, &mut attachments);
                    if let Ok(true) = result {
                        if let Some(store) = &store {
                            if let Err(e) = store.forget() {
                                eprintln!("Could not remove saved phone: {e}");
                            }
                        }
                        break;
                    }
                    if !resumable {
                        break;
                    }
                }
                control.socket.lock().unwrap().take();
            }
        })?;
    Ok(host)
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

fn authenticate(
    stream: &mut Stream,
    credential: &Credential,
    identity: &Identity,
    store: Option<&PairingStore>,
    control: &Control,
) -> Result<bool> {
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
        // Write only after a successful scan, before issuing the resume key.
        if let Some(store) = store {
            store.save(&serde_json::to_vec(identity)?)?;
            if control.stopped.load(Ordering::Acquire) {
                store.forget()?;
                anyhow::bail!("Pairing cancelled");
            }
        }
        let hostname = gethostname::gethostname()
            .to_string_lossy()
            .chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect::<String>();
        let platform = if cfg!(windows) { "Windows" } else { "macOS" };
        write_frame(
            stream,
            &json!({"ok":true,"resume":identity.resume,"computer":hostname,"platform":platform}),
        )?;
    } else {
        write_frame(stream, &json!({"ok":true}))?;
    }
    Ok(resumable)
}

// Only a true result means explicit revocation. EOF, idle timeout, or a network
// failure only end this socket. Foreground phones send snapshots every 1.5s.
fn serve(
    stream: &mut Stream,
    control: &Control,
    calls: &async_channel::Sender<Call>,
    attachments: &mut Vec<tempfile::TempPath>,
) -> Result<bool> {
    // Bound the wait for a half-open socket when Wi-Fi disappears during sleep.
    stream.sock.set_read_timeout(Some(Duration::from_secs(8)))?;
    while !control.stopped.load(Ordering::Acquire) {
        let mut request: Request = serde_json::from_slice(&read_frame(stream, REQUEST_LIMIT)?)?;
        if matches!(request.action, Action::Unpair) {
            let _ = write_frame(stream, &json!({"ok":true}));
            return Ok(true);
        }
        let files = match super::attachments::prepare(&mut request, attachments.len()) {
            Ok(files) => files,
            Err(e) => {
                write_frame(stream, &json!({"ok":false,"error":format!("{e:#}")}))?;
                continue;
            }
        };
        let (reply, rx) = mpsc::sync_channel(1);
        calls
            .try_send(Call { request, reply })
            .map_err(|_| anyhow::anyhow!("Link closed"))?;
        let work = rx.recv_timeout(Duration::from_secs(15))?;
        ensure!(!control.stopped.load(Ordering::Acquire), "Access revoked");
        let response = match work.and_then(|run| run()) {
            Ok(data) => {
                attachments.extend(files);
                json!({"ok":true,"data":data})
            }
            Err(e) => json!({"ok":false,"error":format!("{e:#}")}),
        };
        write_frame(stream, &response)?;
    }
    Ok(false)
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
        bytes = br#"{"ok":false,"error":"Response too large. Open this file on the computer."}"#
            .to_vec();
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

#[cfg(test)]
mod tests {
    use super::{
        read_frame, write_frame, Arc, Credential, Duration, Identity, Instant, Ipv4Addr,
        StreamOwned, TcpListener, TcpStream,
    };
    use anyhow::Result;
    use rustls::{
        pki_types::{CertificateDer, ServerName},
        ClientConfig, ClientConnection, RootCertStore,
    };
    use serde_json::{json, Value};

    #[test]
    fn expired_codes_and_swapped_credentials_are_rejected() {
        let expired = Credential::Pair {
            token: "code".into(),
            deadline: Instant::now(),
        };
        assert!(!expired.accepts(&json!({"pair":"code"})));
        let saved = Credential::Resume("secret".into());
        assert!(!saved.accepts(&json!({"pair":"secret"})));
        assert!(!saved.accepts(&json!({"resume":"code"})));
        assert!(saved.accepts(&json!({"resume":"secret"})));
    }

    #[test]
    fn restored_host_pins_the_same_certificate_and_only_accepts_resume() -> Result<()> {
        let ip = Ipv4Addr::LOCALHOST;
        let listener = TcpListener::bind((ip, 0))?;
        let address = listener.local_addr()?;
        let identity = Identity::create(ip, address.port())?;
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from(identity.cert.clone()))?;
        #[allow(deprecated, reason = "Use the same provider as the server")]
        let provider = rustls::crypto::ring::default_provider();
        let config = Arc::new(
            ClientConfig::builder_with_provider(Arc::new(provider))
                .with_protocol_versions(&[&rustls::version::TLS13])?
                .with_root_certificates(roots)
                .with_no_client_auth(),
        );
        let connect = || -> Result<_> {
            let tcp = TcpStream::connect(address)?;
            tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
            tcp.set_write_timeout(Some(Duration::from_secs(5)))?;
            Ok(StreamOwned::new(
                ClientConnection::new(config.clone(), ServerName::IpAddress(ip.into()))?,
                tcp,
            ))
        };
        let (tx, rx) = async_channel::bounded(1);
        let saved = serde_json::to_vec(&identity)?;
        let host = super::start(listener, serde_json::from_slice(&saved)?, None, false, tx)?;
        assert!(host.invitation.is_none());
        {
            let mut stale = connect()?;
            write_frame(&mut stale, &json!({"pair":"stale"}))?;
            let answer: Value = serde_json::from_slice(&read_frame(&mut stale, 256)?)?;
            assert_eq!(answer["ok"], false);
        }
        let mut client = connect()?;
        write_frame(&mut client, &json!({"resume":identity.resume}))?;
        let reply: Value = serde_json::from_slice(&read_frame(&mut client, 256)?)?;
        assert_eq!(reply["ok"], true);
        assert!(reply.get("resume").is_none());
        host.revoke()?;
        assert!(read_frame(&mut client, 256).is_err());
        assert!(rx.is_empty());
        Ok(())
    }
}
