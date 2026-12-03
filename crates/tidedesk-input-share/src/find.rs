//! One socket per process on the discovery port answers both pairing searches and
//! saved guests looking for a host whose address changed. Every answer is a hint:
//! a saved guest trusts only the certificate it pinned, so a forged reply can at
//! most make it dial an address where the TLS handshake fails, or delay it. A LAN
//! attacker that relays traffic to the real host can get its own address saved;
//! the session still runs only with the pinned host.
use super::*;
use std::sync::{Mutex, MutexGuard};

#[cfg(not(test))]
pub(super) const ANSWER_PORT: u16 = PORT;
// Tests answer on their own port, so a running app never meets them.
#[cfg(test)]
pub(super) const ANSWER_PORT: u16 = PORT + 100;

const PAIRING: &[u8] = b"TKQ5";
const SAVED: &[u8] = b"TKR1";
// Probes are larger than any reply, so a spoofed source gains no amplification.
const PROBE: usize = 512;
const NONCE: usize = 16;

pub(super) type Fingerprint = [u8; 32];

pub(super) fn fingerprint(cert: &[u8]) -> Fingerprint {
    hash(&[cert])
}

pub(super) enum Answer {
    /// Pairing: any searching computer on the LAN may see this one.
    Advert(Vec<u8>),
    /// A listener for one saved guest. Only a computer that knows both certificates
    /// can ask for it or recognise the reply; neither certificate is sent.
    Saved {
        guest: Fingerprint,
        host: Fingerprint,
        port: u16,
    },
}

struct State {
    answers: Vec<(u64, Answer)>,
    next: u64,
    /// A thread serves the port, or keeps trying to bind it.
    running: bool,
    open: bool,
}

/// The answers this process gives on one port.
pub(super) struct Responder {
    port: u16,
    state: Mutex<State>,
}

static RESPONDER: Responder = Responder::new(ANSWER_PORT);

/// Answers on the discovery port until dropped.
pub(super) struct Answering(&'static Responder, u64);
impl Drop for Answering {
    fn drop(&mut self) {
        self.0.state().answers.retain(|(id, _)| *id != self.1);
    }
}

/// Starts answering. The answer stays registered even while another program holds
/// the port: the port is retried every second, and the error says it is not open yet.
pub(super) fn answer(answer: Answer) -> (Answering, Result<()>) {
    RESPONDER.answer(answer)
}

// A port another program holds is tried again this often.
const REBIND: Duration = Duration::from_secs(1);

impl Responder {
    const fn new(port: u16) -> Self {
        Self {
            port,
            state: Mutex::new(State {
                answers: Vec::new(),
                next: 0,
                running: false,
                open: false,
            }),
        }
    }
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn bind(&self) -> Result<UdpSocket> {
        let sock =
            UdpSocket::bind((Ipv4Addr::UNSPECIFIED, self.port)).context("Discovery port in use")?;
        sock.set_read_timeout(Some(Duration::from_millis(200)))?;
        Ok(sock)
    }
    fn answer(&'static self, answer: Answer) -> (Answering, Result<()>) {
        let mut s = self.state();
        let id = s.next;
        s.next += 1;
        s.answers.push((id, answer));
        let open = if s.running {
            if s.open {
                Ok(())
            } else {
                Err(anyhow!("Discovery port in use"))
            }
        } else {
            s.running = true;
            let sock = self.bind();
            s.open = sock.is_ok();
            let (sock, open) = match sock {
                Ok(sock) => (Some(sock), Ok(())),
                Err(e) => (None, Err(e)),
            };
            thread::spawn(move || self.respond(sock));
            open
        };
        (Answering(self, id), open)
    }
    fn respond(&self, mut sock: Option<UdpSocket>) {
        let mut buf = [0; PROBE + 1];
        loop {
            let Some(open) = sock.as_ref() else {
                thread::sleep(REBIND);
                let mut s = self.state();
                if s.answers.is_empty() {
                    s.running = false;
                    return;
                }
                sock = self.bind().ok();
                s.open = sock.is_some();
                continue;
            };
            let got = open.recv_from(&mut buf);
            let (to, replies) = {
                let mut s = self.state();
                if s.answers.is_empty() {
                    // Closed under the lock, so the next answer can bind the port again.
                    s.running = false;
                    s.open = false;
                    drop(sock);
                    return;
                }
                match got {
                    Ok((PROBE, SocketAddr::V4(a))) if private(*a.ip()) => {
                        (a, replies(&s.answers, &buf[..PROBE]))
                    }
                    _ => continue,
                }
            };
            for r in replies {
                let _ = open.send_to(&r, to);
            }
        }
    }
}

fn tag(role: &[u8], nonce: &[u8], guest: &Fingerprint, host: &Fingerprint) -> [u8; 32] {
    hash(&[b"TKR1 ", role, nonce, guest, host])
}

fn replies(answers: &[(u64, Answer)], probe: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for (_, a) in answers {
        match a {
            Answer::Advert(msg) if probe.starts_with(PAIRING) && msg.len() <= PROBE => {
                out.push(msg.clone())
            }
            Answer::Saved { guest, host, port } if probe.starts_with(SAVED) => {
                let nonce = &probe[4..4 + NONCE];
                if probe[4 + NONCE..4 + NONCE + 32] == tag(b"ask", nonce, guest, host) {
                    out.push(saved_reply(nonce, guest, host, *port));
                }
            }
            _ => {}
        }
    }
    out
}

// The port is inside the reply's tag, so a copied reply cannot name another port.
fn answer_tag(nonce: &[u8], port: u16, guest: &Fingerprint, host: &Fingerprint) -> [u8; 32] {
    tag(
        &[b"answer".as_slice(), &port.to_be_bytes()].concat(),
        nonce,
        guest,
        host,
    )
}

fn saved_reply(nonce: &[u8], guest: &Fingerprint, host: &Fingerprint, port: u16) -> Vec<u8> {
    let mut r = SAVED.to_vec();
    r.extend(nonce);
    r.extend(answer_tag(nonce, port, guest, host));
    r.extend(port.to_be_bytes());
    r
}

fn saved_probe(nonce: &[u8; NONCE], guest: &Fingerprint, host: &Fingerprint) -> [u8; PROBE] {
    let mut p = [0; PROBE];
    p[..4].copy_from_slice(SAVED);
    p[4..4 + NONCE].copy_from_slice(nonce);
    p[4 + NONCE..4 + NONCE + 32].copy_from_slice(&tag(b"ask", nonce, guest, host));
    p
}

/// The host port a reply names, when it answers this probe for this pair.
fn saved_port(reply: &[u8], nonce: &[u8], guest: &Fingerprint, host: &Fingerprint) -> Option<u16> {
    let len = 4 + NONCE + 32 + 2;
    (reply.len() == len && reply.starts_with(SAVED) && &reply[4..4 + NONCE] == nonce)
        .then_some(())?;
    let port = u16::from_be_bytes([reply[len - 2], reply[len - 1]]);
    (reply[4 + NONCE..len - 2] == answer_tag(nonce, port, guest, host)).then_some(())?;
    quic::HOST_PORTS.contains(&port).then_some(port)
}

/// Computers on the LAN that hold a listener for this guest and host. Waits up to
/// `wait`, and a moment more once the first one answers.
pub(super) fn saved_hosts(
    targets: &BTreeSet<Ipv4Addr>,
    guest: &Fingerprint,
    host: &Fingerprint,
    cancel: &Cancel,
    wait: Duration,
) -> Result<Vec<SocketAddr>> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    sock.set_broadcast(true)?;
    sock.set_read_timeout(Some(Duration::from_millis(100)))?;
    let mut nonce = [0; NONCE];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| anyhow!("Random source unavailable"))?;
    let probe = saved_probe(&nonce, guest, host);
    let mut found = Vec::new();
    let mut until = Instant::now() + wait;
    let mut next = Instant::now();
    let mut buf = [0; 128];
    while Instant::now() < until {
        check(cancel)?;
        if Instant::now() >= next {
            for t in targets {
                let _ = sock.send_to(&probe, (*t, ANSWER_PORT));
            }
            next = Instant::now() + Duration::from_millis(500);
        }
        match sock.recv_from(&mut buf) {
            Ok((len, SocketAddr::V4(from))) if private(*from.ip()) => {
                if let Some(port) = saved_port(&buf[..len], &nonce, guest, host) {
                    let addr = SocketAddr::new((*from.ip()).into(), port);
                    if !found.contains(&addr) && found.len() < 8 {
                        found.push(addr);
                        until = until.min(Instant::now() + Duration::from_millis(400));
                    }
                }
            }
            Ok(_) => {}
            // A target can answer with ICMP port-unreachable; keep listening.
            Err(e)
                if timeout(&e)
                    || matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionRefused
                    ) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Fingerprint, Fingerprint) {
        (
            fingerprint(b"guest certificate"),
            fingerprint(b"host certificate"),
        )
    }

    #[test]
    fn saved_host_answers_only_its_own_guest_without_a_certificate() {
        let (guest, host) = pair();
        let stranger = fingerprint(b"another guest");
        let answers = vec![
            (
                0,
                Answer::Advert(b"TKS5 advert with a certificate".to_vec()),
            ),
            (
                1,
                Answer::Saved {
                    guest,
                    host,
                    port: *quic::HOST_PORTS.start(),
                },
            ),
        ];
        let nonce = [7; NONCE];
        let got = replies_for(&answers, &nonce, &guest, &host);
        assert_eq!(got.len(), 1, "only the saved answer, never the advert");
        let reply = &got[0];
        assert!(reply.len() < PROBE);
        assert!(!reply.windows(4).any(|w| w == b"TKS5"));
        assert!(!reply.windows(32).any(|w| w == guest || w == host));
        assert_eq!(
            saved_port(reply, &nonce, &guest, &host),
            Some(*quic::HOST_PORTS.start())
        );
        // Another guest, another nonce or the other role's tag are not recognised.
        assert!(replies_for(&answers, &nonce, &stranger, &host).is_empty());
        assert_eq!(saved_port(reply, &[8; NONCE], &guest, &host), None);
        assert_eq!(saved_port(reply, &nonce, &stranger, &host), None);
        let mut echoed = saved_probe(&nonce, &guest, &host)[..reply.len()].to_vec();
        echoed[reply.len() - 2..].copy_from_slice(&reply[reply.len() - 2..]);
        assert_eq!(saved_port(&echoed, &nonce, &guest, &host), None);
        // Pairing searches still see the advert.
        let mut search = [0; PROBE];
        search[..4].copy_from_slice(PAIRING);
        assert_eq!(replies(&answers, &search).len(), 1);
    }

    fn replies_for(
        answers: &[(u64, Answer)],
        nonce: &[u8; NONCE],
        guest: &Fingerprint,
        host: &Fingerprint,
    ) -> Vec<Vec<u8>> {
        replies(answers, &saved_probe(nonce, guest, host))
    }

    #[test]
    fn a_reply_naming_a_port_outside_the_host_ports_is_ignored() {
        let (guest, host) = pair();
        let nonce = [1; NONCE];
        let reply = saved_reply(&nonce, &guest, &host, 22);
        assert_eq!(saved_port(&reply, &nonce, &guest, &host), None);
        // A copied reply with another port written in fails its tag.
        let mut copied = saved_reply(&nonce, &guest, &host, *quic::HOST_PORTS.start());
        let len = copied.len();
        copied[len - 2..].copy_from_slice(&quic::HOST_PORTS.end().to_be_bytes());
        assert_eq!(saved_port(&copied, &nonce, &guest, &host), None);
    }

    #[test]
    fn a_saved_guest_finds_its_host_over_the_socket() -> Result<()> {
        let guest = fingerprint(b"socket guest");
        let host = fingerprint(b"socket host");
        let lan = BTreeSet::from([Ipv4Addr::LOCALHOST]);
        let cancel = Arc::new(AtomicBool::new(false));
        let port = *quic::HOST_PORTS.end();
        let (answering, open) = answer(Answer::Saved { guest, host, port });
        open?;
        let found = saved_hosts(&lan, &guest, &host, &cancel, Duration::from_secs(3))?;
        assert_eq!(found, vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port))]);
        drop(answering);
        let gone = saved_hosts(&lan, &guest, &host, &cancel, Duration::from_millis(700))?;
        assert!(gone.is_empty());
        Ok(())
    }

    #[test]
    fn pairing_and_saved_guests_share_the_port() -> Result<()> {
        let guest = fingerprint(b"shared guest");
        let host = fingerprint(b"shared host");
        let port = *quic::HOST_PORTS.start();
        let (saved, open) = answer(Answer::Saved { guest, host, port });
        open?;
        let (advert, open) = answer(Answer::Advert(advert(port, b"cert", "Shared PC")));
        open?;
        let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        sock.set_read_timeout(Some(Duration::from_millis(200)))?;
        let mut search = [0u8; PROBE];
        search[..4].copy_from_slice(PAIRING);
        let mut buf = [0; 1200];
        let until = Instant::now() + Duration::from_secs(3);
        let seen = loop {
            ensure!(Instant::now() < until, "no pairing advert");
            sock.send_to(&search, (Ipv4Addr::LOCALHOST, ANSWER_PORT))?;
            if let Ok((len, from)) = sock.recv_from(&mut buf)
                && let Some(p) = peer(&buf[..len], from)
                && p.name == "Shared PC"
            {
                break p;
            }
        };
        assert_eq!(seen.addr.port(), port);
        let lan = BTreeSet::from([Ipv4Addr::LOCALHOST]);
        let cancel = Arc::new(AtomicBool::new(false));
        let found = saved_hosts(&lan, &guest, &host, &cancel, Duration::from_secs(3))?;
        assert_eq!(found, vec![SocketAddr::from((Ipv4Addr::LOCALHOST, port))]);
        drop((saved, advert));
        Ok(())
    }

    fn bindable(port: u16, within: Duration) -> bool {
        let until = Instant::now() + within;
        loop {
            if UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok() {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn the_port_closes_with_the_last_answer_and_a_held_port_is_retried() -> Result<()> {
        // Its own port, apart from the shared responder the other tests use.
        let port = ANSWER_PORT + 10;
        let responder: &'static Responder = Box::leak(Box::new(Responder::new(port)));
        let (guest, host) = pair();
        let saved = || Answer::Saved {
            guest,
            host,
            port: *quic::HOST_PORTS.start(),
        };
        for _ in 0..2 {
            let (first, open) = responder.answer(saved());
            open?;
            let (second, open) = responder.answer(saved());
            open?;
            drop(first);
            assert!(
                !bindable(port, Duration::from_millis(500)),
                "still answering"
            );
            drop(second);
            assert!(
                bindable(port, Duration::from_secs(2)),
                "closed after the last"
            );
        }
        // Another program holds the port: the answer waits and takes it once free.
        let holder = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))?;
        let (waiting, open) = responder.answer(saved());
        assert!(open.is_err());
        assert!(responder.answer(saved()).1.is_err());
        drop(holder);
        let until = Instant::now() + Duration::from_secs(5);
        while !responder.state().open {
            ensure!(Instant::now() < until, "the port was not taken again");
            thread::sleep(Duration::from_millis(50));
        }
        assert!(!bindable(port, Duration::from_millis(300)));
        drop(waiting);
        assert!(bindable(port, Duration::from_secs(2)));
        Ok(())
    }
}
