//! A name's IPv4 address asked of a given DNS server: a machine on a VPN often has no route to the domain's own
//! names through its resolver, while the domain controller answers for them.

use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs as _, UdpSocket};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(4);

/// The query for `name`'s A record, with id `id`.
#[must_use]
pub fn query(name: &str, id: u16) -> Vec<u8> {
    let mut packet = Vec::with_capacity(32 + name.len());
    packet.extend_from_slice(&id.to_be_bytes());
    // A standard query that asks for recursion; one question.
    packet.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.trim_end_matches('.').split('.') {
        let label = &label.as_bytes()[..label.len().min(63)];
        packet.push(u8::try_from(label.len()).unwrap_or(63));
        packet.extend_from_slice(label);
    }
    packet.extend_from_slice(&[0, 0, 1, 0, 1]);
    packet
}

/// Skips a name in a reply, labels or a pointer; where it ends.
fn skip_name(reply: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let length = *reply.get(at)?;
        if length & 0xc0 == 0xc0 {
            return Some(at + 2);
        }
        if length == 0 {
            return Some(at + 1);
        }
        at += 1 + usize::from(length);
    }
}

/// The first A record of a reply to the query with id `id`.
#[must_use]
pub fn answer(reply: &[u8], id: u16) -> Option<Ipv4Addr> {
    if reply.len() < 12 || reply[..2] != id.to_be_bytes() || reply[3] & 0x0f != 0 {
        return None;
    }
    let questions = u16::from_be_bytes([reply[4], reply[5]]);
    let answers = u16::from_be_bytes([reply[6], reply[7]]);
    let mut at = 12;
    for _ in 0..questions {
        at = skip_name(reply, at)? + 4;
    }
    for _ in 0..answers {
        at = skip_name(reply, at)?;
        let kind = u16::from_be_bytes([*reply.get(at)?, *reply.get(at + 1)?]);
        let length = usize::from(u16::from_be_bytes([*reply.get(at + 8)?, *reply.get(at + 9)?]));
        let data = reply.get(at + 10..at + 10 + length)?;
        if kind == 1 && length == 4 {
            return Some(Ipv4Addr::new(data[0], data[1], data[2], data[3]));
        }
        at += 10 + length;
    }
    None
}

/// `name`'s address as the DNS server at `server` (port 53) knows it.
#[must_use]
pub fn lookup(name: &str, server: &str) -> Option<Ipv4Addr> {
    let target: SocketAddr = (server.trim(), 53).to_socket_addrs().ok()?.next()?;
    let socket = UdpSocket::bind(if target.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).ok()?;
    socket.set_read_timeout(Some(WAIT)).ok()?;
    let mut id = [0u8; 2];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut id).ok()?;
    let id = u16::from_be_bytes(id);
    socket.send_to(&query(name, id), target).ok()?;
    let mut reply = [0u8; 1500];
    let (size, _) = socket.recv_from(&mut reply).ok()?;
    answer(&reply[..size], id)
}

/// Whether this machine's own resolver finds `name`.
#[must_use]
pub fn resolves(name: &str) -> bool {
    (name.trim(), 80)
        .to_socket_addrs()
        .is_ok_and(|mut a| a.next().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_s_address_is_read_past_its_question_and_a_cname() {
        let mut reply = query("mail.corp.example", 7);
        reply[2] = 0x81;
        reply[3] = 0x80;
        reply[7] = 2;
        // A CNAME to the question's name, then the A record, both named by a pointer to the question.
        reply.extend_from_slice(&[0xc0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 2, 0xc0, 12]);
        reply.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 10, 0, 0, 5]);
        assert_eq!(answer(&reply, 7), Some(Ipv4Addr::new(10, 0, 0, 5)));
    }

    #[test]
    fn a_reply_to_another_query_is_ignored() {
        let mut reply = query("mail.corp.example", 7);
        reply[2] = 0x81;
        assert_eq!(answer(&reply, 8), None);
    }
}
