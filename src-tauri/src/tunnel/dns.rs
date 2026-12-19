//! The few DNS messages a tunnel needs: one A or AAAA question out, the
//! addresses back. Resolution happens on the far side of the route, so the
//! name never reaches this computer's resolver.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const TYPE_A: u16 = 1;
pub const TYPE_AAAA: u16 = 28;
const CLASS_IN: u16 = 1;
const HEADER_LEN: usize = 12;
const MAX_NAME_LEN: usize = 253;

/// What a server said about one question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
  /// At least one address of the asked type.
  Addresses(Vec<IpAddr>),
  /// The name exists but has no address of the asked type.
  NoRecords,
  /// NXDOMAIN.
  NoSuchName,
  /// Any other error code.
  Failed,
}

/// A recursive query for `name`. `None` when `name` is not a DNS name.
pub fn query(id: u16, name: &str, qtype: u16) -> Option<Vec<u8>> {
  let mut message = Vec::with_capacity(HEADER_LEN + name.len() + 6);
  message.extend_from_slice(&id.to_be_bytes());
  // Standard query, recursion desired.
  message.extend_from_slice(&[0x01, 0x00]);
  // One question, no other records.
  message.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]);
  write_name(&mut message, name)?;
  message.extend_from_slice(&qtype.to_be_bytes());
  message.extend_from_slice(&CLASS_IN.to_be_bytes());
  Some(message)
}

/// Reads the reply to the query [`query`] built with `id` and `qtype`.
/// `None` when the message is not that reply or is malformed.
pub fn parse_response(id: u16, qtype: u16, message: &[u8]) -> Option<Answer> {
  if message.len() < HEADER_LEN || u16::from_be_bytes([message[0], message[1]]) != id {
    return None;
  }
  let flags = u16::from_be_bytes([message[2], message[3]]);
  if flags & 0x8000 == 0 {
    return None;
  }
  match flags & 0x000f {
    0 => {}
    3 => return Some(Answer::NoSuchName),
    _ => return Some(Answer::Failed),
  }
  let questions = u16::from_be_bytes([message[4], message[5]]);
  let answers = u16::from_be_bytes([message[6], message[7]]);
  let mut at = HEADER_LEN;
  for _ in 0..questions {
    at = skip_name(message, at)? + 4;
  }
  let mut found = Vec::new();
  for _ in 0..answers {
    at = skip_name(message, at)?;
    let fixed = message.get(at..at + 10)?;
    let rtype = u16::from_be_bytes([fixed[0], fixed[1]]);
    let class = u16::from_be_bytes([fixed[2], fixed[3]]);
    let len = usize::from(u16::from_be_bytes([fixed[8], fixed[9]]));
    at += 10;
    let data = message.get(at..at + len)?;
    at += len;
    if class != CLASS_IN || rtype != qtype {
      // CNAME records precede the addresses they lead to.
      continue;
    }
    match (rtype, data.len()) {
      (TYPE_A, 4) => found.push(IpAddr::V4(Ipv4Addr::new(
        data[0], data[1], data[2], data[3],
      ))),
      (TYPE_AAAA, 16) => {
        let octets: [u8; 16] = data.try_into().ok()?;
        found.push(IpAddr::V6(Ipv6Addr::from(octets)));
      }
      _ => return None,
    }
  }
  Some(if found.is_empty() {
    Answer::NoRecords
  } else {
    Answer::Addresses(found)
  })
}

fn write_name(out: &mut Vec<u8>, name: &str) -> Option<()> {
  let name = name.strip_suffix('.').unwrap_or(name);
  if name.is_empty() || name.len() > MAX_NAME_LEN {
    return None;
  }
  for label in name.split('.') {
    if label.is_empty()
      || label.len() > 63
      || !label
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
      return None;
    }
    out.push(label.len() as u8);
    out.extend_from_slice(label.as_bytes());
  }
  out.push(0);
  Some(())
}

/// Offset just past the name at `at`.
fn skip_name(message: &[u8], mut at: usize) -> Option<usize> {
  loop {
    let len = *message.get(at)?;
    match len {
      0 => return Some(at + 1),
      // A pointer ends the name in this position.
      l if l & 0xc0 == 0xc0 => {
        message.get(at + 1)?;
        return Some(at + 2);
      }
      l if l & 0xc0 == 0 => at += 1 + usize::from(l),
      _ => return None,
    }
  }
}

/// The name and type of the one question in `message`. For the test servers
/// that answer through a fake route.
#[cfg(test)]
pub fn parse_query(message: &[u8]) -> Option<(u16, String, u16)> {
  if message.len() < HEADER_LEN {
    return None;
  }
  let id = u16::from_be_bytes([message[0], message[1]]);
  let mut labels = Vec::new();
  let mut at = HEADER_LEN;
  loop {
    let len = usize::from(*message.get(at)?);
    if len == 0 {
      at += 1;
      break;
    }
    // A question name is never compressed.
    if len & 0xc0 != 0 {
      return None;
    }
    labels.push(String::from_utf8(message.get(at + 1..at + 1 + len)?.to_vec()).ok()?);
    at += 1 + len;
  }
  let qtype = u16::from_be_bytes([*message.get(at)?, *message.get(at + 1)?]);
  Some((id, labels.join("."), qtype))
}

/// A reply to `query` with `addresses` as answers, or NXDOMAIN when `None`.
#[cfg(test)]
pub fn response(query: &[u8], addresses: Option<&[IpAddr]>) -> Vec<u8> {
  let (_, _, qtype) = parse_query(query).expect("a query");
  let question_end = skip_name(query, HEADER_LEN).expect("a name") + 4;
  let mut out = query[..question_end].to_vec();
  // Response, recursion desired and available.
  out[2] = 0x81;
  out[3] = if addresses.is_some() { 0x80 } else { 0x83 };
  let matching: Vec<&IpAddr> = addresses
    .unwrap_or_default()
    .iter()
    .filter(|ip| match ip {
      IpAddr::V4(_) => qtype == TYPE_A,
      IpAddr::V6(_) => qtype == TYPE_AAAA,
    })
    .collect();
  out[6..8].copy_from_slice(&(matching.len() as u16).to_be_bytes());
  for ip in matching {
    // Pointer to the question name.
    out.extend_from_slice(&[0xc0, HEADER_LEN as u8]);
    out.extend_from_slice(&qtype.to_be_bytes());
    out.extend_from_slice(&CLASS_IN.to_be_bytes());
    out.extend_from_slice(&60u32.to_be_bytes());
    match ip {
      IpAddr::V4(v4) => {
        out.extend_from_slice(&4u16.to_be_bytes());
        out.extend_from_slice(&v4.octets());
      }
      IpAddr::V6(v6) => {
        out.extend_from_slice(&16u16.to_be_bytes());
        out.extend_from_slice(&v6.octets());
      }
    }
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn query_and_response_round_trip() {
    let message = query(0x1234, "example.com.", TYPE_A).unwrap();
    assert_eq!(
      parse_query(&message),
      Some((0x1234, "example.com".to_string(), TYPE_A))
    );
    let ip: IpAddr = "192.0.2.7".parse().unwrap();
    let reply = response(&message, Some(&[ip, "2001:db8::7".parse().unwrap()]));
    assert_eq!(
      parse_response(0x1234, TYPE_A, &reply),
      Some(Answer::Addresses(vec![ip]))
    );
    assert_eq!(parse_response(0x4321, TYPE_A, &reply), None);
    assert_eq!(parse_response(0x1234, TYPE_A, &message), None);
  }

  #[test]
  fn nxdomain_and_empty_answers_are_told_apart() {
    let message = query(7, "missing.test", TYPE_AAAA).unwrap();
    assert_eq!(
      parse_response(7, TYPE_AAAA, &response(&message, None)),
      Some(Answer::NoSuchName)
    );
    let only_v4: IpAddr = "192.0.2.1".parse().unwrap();
    assert_eq!(
      parse_response(7, TYPE_AAAA, &response(&message, Some(&[only_v4]))),
      Some(Answer::NoRecords)
    );
  }

  #[test]
  fn cname_records_are_skipped() {
    let message = query(9, "www.example.com", TYPE_A).unwrap();
    let mut reply = message.clone();
    reply[2] = 0x81;
    reply[3] = 0x80;
    reply[7] = 2;
    // CNAME to "a.b", then the A record of the alias.
    reply.extend_from_slice(&[0xc0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 5, 1, b'a', 1, b'b', 0]);
    reply.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 198, 51, 100, 9]);
    assert_eq!(
      parse_response(9, TYPE_A, &reply),
      Some(Answer::Addresses(vec!["198.51.100.9".parse().unwrap()]))
    );
  }

  #[test]
  fn invalid_names_and_truncated_replies_are_refused() {
    for name in [
      "",
      "a..b",
      "bad name.com",
      &"x".repeat(64),
      &"a.".repeat(130),
    ] {
      assert_eq!(query(1, name, TYPE_A), None, "{name}");
    }
    let message = query(3, "example.com", TYPE_A).unwrap();
    let reply = response(&message, Some(&["192.0.2.1".parse().unwrap()]));
    assert_eq!(parse_response(3, TYPE_A, &reply[..reply.len() - 2]), None);
  }
}
