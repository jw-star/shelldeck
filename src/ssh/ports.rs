//! Listening TCP ports and who is connected to them, as `ss` reports it.

use std::collections::{HashMap, HashSet};

use tokio::sync::mpsc;

use super::{
    client::{ConnectError, Session},
    probe::{Update, sections},
    processes::ProcessId,
};

/// `ss` rather than /proc/net/tcp: only the kernel's socket diagnostics have
/// the byte counters of a connection. The sbin folders are often missing from
/// the PATH of a non-root user.
const PROBE: &str = r#"
LC_ALL=C; PATH=$PATH:/usr/sbin:/sbin; export LC_ALL PATH
if ! command -v ss >/dev/null; then echo "@@missing"; echo "@@end"; exit; fi
while :; do
  echo "@@uptime"; cat /proc/uptime
  echo "@@listening"; ss -tlnp
  echo "@@established"; ss -tni state established
  echo "@@end" || exit
  sleep 2
done 2>/dev/null
"#;

#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    /// Unknown when the process belongs to someone else and we are not root.
    pub process: Option<ProcessId>,
    pub ip: String,
    pub port: u16,
    /// Different remote addresses.
    pub peers: usize,
    pub connections: usize,
    /// Bytes per second, once there are two samples to compare.
    pub traffic: Option<Traffic>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Traffic {
    pub upload: f64,
    pub download: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Address {
    ip: String,
    port: u16,
    /// Written as `::ffff:1.2.3.4`: IPv4 on a socket that takes both.
    is_mapped: bool,
}

impl Address {
    fn parse(text: &str) -> Option<Self> {
        let (ip, port) = text.rsplit_once(':')?;
        let ip = ip.trim_start_matches('[').trim_end_matches(']');
        let ip = ip.split('%').next().unwrap_or(ip);
        let mapped = ip.strip_prefix("::ffff:").filter(|ip| ip.contains('.'));
        Some(Self {
            ip: mapped.unwrap_or(ip).to_owned(),
            port: port.parse().ok()?,
            is_mapped: mapped.is_some(),
        })
    }

    /// How well a socket listening here explains a connection to `local`.
    /// The same port can be open on several addresses.
    fn fit(&self, local: &Self) -> u8 {
        if self.port != local.port {
            return 0;
        }
        let is_plain_v4 = local.ip.contains('.') && !local.is_mapped;
        match self.ip.as_str() {
            ip if ip == local.ip => 3,
            "0.0.0.0" if is_plain_v4 => 2,
            "*" => 2,
            "::" if is_plain_v4 => 1,
            "::" => 2,
            _ => 0,
        }
    }
}

struct Connection {
    local: Address,
    peer: Address,
    sent: u64,
    received: u64,
}

struct Listener {
    address: Address,
    process: Option<ProcessId>,
}

struct Sample {
    uptime: f64,
    listeners: Vec<Listener>,
    connections: Vec<Connection>,
}

impl Sample {
    fn parse(text: &str) -> Option<Self> {
        let sections = sections(text);
        let lines = |name: &str| sections.get(name).map(Vec::as_slice).unwrap_or_default();
        Some(Self {
            uptime: lines("uptime").first()?.split_whitespace().next()?.parse().ok()?,
            listeners: parse_listeners(lines("listening")),
            connections: parse_connections(lines("established")),
        })
    }

    fn ports(&self, before: Option<&Self>) -> Vec<Port> {
        let seconds = before.map(|before| self.uptime - before.uptime).filter(|passed| *passed > 0.);
        let earlier: HashMap<(&Address, &Address), &Connection> = before
            .iter()
            .flat_map(|before| &before.connections)
            .map(|connection| ((&connection.local, &connection.peer), connection))
            .collect();
        let mut peers: Vec<HashSet<&str>> = vec![HashSet::new(); self.listeners.len()];
        let mut ports: Vec<Port> = self
            .listeners
            .iter()
            .map(|listener| Port {
                process: listener.process.clone(),
                ip: listener.address.ip.clone(),
                port: listener.address.port,
                peers: 0,
                connections: 0,
                traffic: seconds.map(|_| Traffic::default()),
            })
            .collect();
        for connection in &self.connections {
            let best = (0..self.listeners.len())
                .map(|index| (self.listeners[index].address.fit(&connection.local), index))
                .filter(|(fit, _)| *fit > 0)
                .max_by_key(|(fit, _)| *fit);
            // The rest are connections this server made itself.
            let Some((_, index)) = best else {
                continue;
            };
            peers[index].insert(&connection.peer.ip);
            let port = &mut ports[index];
            port.connections += 1;
            if let (Some(traffic), Some(seconds)) = (&mut port.traffic, seconds) {
                // A connection that is new carried all of its bytes since then.
                let (sent, received) = earlier
                    .get(&(&connection.local, &connection.peer))
                    .map_or((0, 0), |earlier| (earlier.sent, earlier.received));
                traffic.upload += connection.sent.saturating_sub(sent) as f64 / seconds;
                traffic.download += connection.received.saturating_sub(received) as f64 / seconds;
            }
        }
        for (port, peers) in ports.iter_mut().zip(peers) {
            port.peers = peers.len();
        }
        ports
    }
}

/// One entry per address and port, however many workers share it.
fn parse_listeners(lines: &[&str]) -> Vec<Listener> {
    let mut listeners: Vec<Listener> = Vec::new();
    for line in lines {
        let Some((address, _)) = parse_addresses(line) else {
            continue;
        };
        let process = parse_process(line);
        match listeners.iter_mut().find(|known| known.address == address) {
            Some(known) => {
                known.process = [known.process.take(), process]
                    .into_iter()
                    .flatten()
                    .min_by_key(|process| process.pid);
            }
            None => listeners.push(Listener { address, process }),
        }
    }
    listeners
}

/// The local address, and the peer's unless it is a wildcard.
fn parse_addresses(line: &str) -> Option<(Address, Option<Address>)> {
    // [State] Recv-Q Send-Q Local Peer; the state is left out when filtered by.
    let mut fields = line.split_whitespace().skip_while(|field| field.parse::<u64>().is_err());
    let local = Address::parse(fields.nth(2)?)?;
    Some((local, fields.next().and_then(Address::parse)))
}

/// `users:(("nginx",pid=1111,fd=6),("nginx",pid=1110,fd=6))`. The lowest pid
/// is the one that opened the port; the others inherited it.
fn parse_process(line: &str) -> Option<ProcessId> {
    let (_, users) = line.split_once("users:((")?;
    users
        .split("),(")
        .filter_map(|user| {
            let (name, rest) = user.strip_prefix('"')?.split_once("\",pid=")?;
            let pid = rest.split(',').next()?.parse().ok()?;
            Some(ProcessId { pid, name: name.to_owned() })
        })
        .min_by_key(|process| process.pid)
}

/// Each connection is followed by an indented line with its counters.
fn parse_connections(lines: &[&str]) -> Vec<Connection> {
    let mut connections: Vec<Connection> = Vec::new();
    let mut is_known = false;
    for line in lines {
        if !line.starts_with(char::is_whitespace) {
            let parsed = parse_addresses(line).and_then(|(local, peer)| Some((local, peer?)));
            is_known = parsed.is_some();
            connections
                .extend(parsed.map(|(local, peer)| Connection { local, peer, sent: 0, received: 0 }));
        } else if let Some(connection) = connections.last_mut().filter(|_| is_known) {
            let counter = |name: &str| {
                line.split_whitespace()
                    .find_map(|field| field.strip_prefix(name)?.parse().ok())
                    // Left out while it is zero.
                    .unwrap_or(0)
            };
            connection.sent = counter("bytes_acked:");
            connection.received = counter("bytes_received:");
        }
    }
    connections
}

impl Session {
    /// Closes when collecting stopped.
    pub async fn watch_ports(&self) -> Result<mpsc::Receiver<Update<Port>>, ConnectError> {
        self.watch_rows(PROBE, Sample::parse, Sample::ports).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEFORE: &str = r#"@@uptime
100.00 1
@@listening
State  Recv-Q Send-Q Local Address:Port  Peer Address:Port Process
LISTEN 0      511          0.0.0.0:80         0.0.0.0:*    users:(("nginx",pid=1111,fd=6),("nginx",pid=1110,fd=6))
LISTEN 0      511             [::]:80            [::]:*    users:(("nginx",pid=1110,fd=7))
LISTEN 0      128          0.0.0.0:22         0.0.0.0:*    users:(("sshd",pid=1006,fd=3))
LISTEN 0      4096   127.0.0.53%lo:53         0.0.0.0:*
LISTEN 0      4096               *:8080             *:*    users:(("my app (x)",pid=7,fd=3))
@@established
Recv-Q Send-Q Local Address:Port  Peer Address:Port
0      0      10.0.0.1:22   9.9.9.9:5000
	 cubic wscale:7,7 rto:204 bytes_sent:1100 bytes_acked:1000 bytes_received:500 segs_out:9
0      36     10.0.0.1:22   9.9.9.9:5001
	 cubic wscale:7,7 rto:204
0      0      10.0.0.1:40000   1.1.1.1:443
	 cubic bytes_acked:5 bytes_received:5
0      0      [2001:db8::1]:80   [2001:db8::2]:6000
	 cubic bytes_acked:5
0      0      [::ffff:10.0.0.1]:8080   [::ffff:8.8.8.8]:7000
	 cubic bytes_acked:5
"#;

    fn port(ports: &[Port], ip: &str, number: u16) -> Port {
        ports.iter().find(|port| (port.ip.as_str(), port.port) == (ip, number)).unwrap().clone()
    }

    #[test]
    fn ports_have_their_process_and_connections() {
        let ports = Sample::parse(BEFORE).unwrap().ports(None);
        assert_eq!(ports.len(), 5);
        let web = port(&ports, "0.0.0.0", 80);
        assert_eq!(web.process, Some(ProcessId { pid: 1110, name: "nginx".into() }));
        assert_eq!((web.connections, web.traffic), (0, None));
        assert_eq!(port(&ports, "::", 80).connections, 1);
        let ssh = port(&ports, "0.0.0.0", 22);
        assert_eq!((ssh.peers, ssh.connections), (1, 2));
        assert_eq!(port(&ports, "127.0.0.53", 53).process, None);
        let app = port(&ports, "*", 8080);
        assert_eq!(app.process.unwrap().name, "my app (x)");
        assert_eq!(app.connections, 1);
    }

    #[test]
    fn traffic_is_what_moved_between_two_samples() {
        let now = BEFORE
            .replace("100.00 1", "102.00 1")
            .replace("bytes_acked:1000 bytes_received:500", "bytes_acked:5000 bytes_received:700")
            .replace("9.9.9.9:5001\n\t cubic", "8.8.4.4:5002\n\t cubic bytes_acked:200");
        let before = Sample::parse(BEFORE).unwrap();
        let ssh = port(&Sample::parse(&now).unwrap().ports(Some(&before)), "0.0.0.0", 22);
        assert_eq!(ssh.peers, 2);
        assert_eq!(ssh.traffic, Some(Traffic { upload: 2100., download: 100. }));
    }

    #[test]
    fn workers_with_their_own_socket_share_one_row() {
        let listeners = parse_listeners(&[
            r#"LISTEN 0 1 0.0.0.0:443 0.0.0.0:* users:(("w",pid=9,fd=1))"#,
            r#"LISTEN 0 1 0.0.0.0:443 0.0.0.0:* users:(("w",pid=8,fd=1))"#,
        ]);
        assert_eq!(listeners.len(), 1);
        assert_eq!(listeners[0].process.as_ref().unwrap().pid, 8);
    }

    #[test]
    fn old_versions_write_wildcards_differently() {
        let lines = ["LISTEN 0 128 *:22 *:*", "LISTEN 0 128 :::22 :::*"];
        let local = Address::parse("10.0.0.1:22").unwrap();
        let fits: Vec<u8> =
            parse_listeners(&lines).iter().map(|listener| listener.address.fit(&local)).collect();
        assert_eq!(fits, [2, 1]);
    }

    #[test]
    fn a_server_without_ss_is_recognized() {
        assert!(Sample::parse("@@missing\n").is_none());
    }
}
