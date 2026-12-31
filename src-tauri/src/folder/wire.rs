//! Talks to the adb server's socket: one long connection for files, one
//! short connection for each shell command.
//!
//! `adb push` starts a program for each call, writes to the final name, and
//! says nothing about a file until all are done. A folder of thousands of
//! small files needs one connection, and a file must not be seen before it is
//! whole.

use crate::adb::serial::Serial;
use crate::runtime::adb_server::SERVER_PORT;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How often a blocked read or write asks whether it should go on.
const TICK: Duration = Duration::from_secs(1);
/// Silence after which a connection counts as dead.
const SILENCE: Duration = Duration::from_secs(60);
/// The largest piece of a file that adbd takes at once.
const CHUNK: usize = 64 * 1024;
/// The adb server takes no longer request.
pub const MAX_COMMAND: usize = 16 * 1024;

const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFREG: u32 = 0o100_000;
const NOT_FOUND: u32 = 2;

/// Asked while a call waits. An error ends the call.
pub type GoOn<'a> = &'a dyn Fn() -> io::Result<()>;

/// A file or folder, as Android's `lstat` has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
  pub name: String,
  pub folder: bool,
  /// A plain file. False for a link, a socket and the like.
  pub file: bool,
  pub size: u64,
  /// Seconds since the epoch.
  pub time: i64,
}

fn node(name: String, mode: u32, size: u64, time: i64) -> Node {
  Node {
    name,
    folder: mode & S_IFMT == S_IFDIR,
    file: mode & S_IFMT == S_IFREG,
    size,
    time,
  }
}

/// Wait for bytes in steps of [`TICK`], so that a stop or a pause is seen.
fn patient<T>(go_on: GoOn, step: impl FnMut() -> io::Result<T>) -> io::Result<T> {
  patient_for(SILENCE, go_on, step)
}

fn patient_for<T>(
  silence: Duration,
  go_on: GoOn,
  mut step: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
  let since = Instant::now();
  loop {
    match step() {
      Err(e)
        if matches!(
          e.kind(),
          io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
        ) =>
      {
        go_on()?;
        if since.elapsed() > silence {
          return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the emulator does not answer",
          ));
        }
      }
      other => return other,
    }
  }
}

fn read_exact(stream: &mut impl Read, buffer: &mut [u8], go_on: GoOn) -> io::Result<()> {
  let mut at = 0;
  while at < buffer.len() {
    match patient(go_on, || stream.read(&mut buffer[at..]))? {
      0 => return Err(io::ErrorKind::UnexpectedEof.into()),
      read => at += read,
    }
  }
  Ok(())
}

fn write_all(stream: &mut impl Write, mut bytes: &[u8], go_on: GoOn) -> io::Result<()> {
  while !bytes.is_empty() {
    match patient(go_on, || stream.write(bytes))? {
      0 => return Err(io::ErrorKind::WriteZero.into()),
      written => bytes = &bytes[written..],
    }
  }
  Ok(())
}

fn ask(stream: &mut TcpStream, service: &str, go_on: GoOn) -> io::Result<()> {
  if service.len() > usize::from(u16::MAX) {
    return Err(io::Error::other("the adb request is too long"));
  }
  let request = format!("{:04x}{service}", service.len());
  write_all(stream, request.as_bytes(), go_on)?;
  let mut status = [0u8; 4];
  read_exact(stream, &mut status, go_on)?;
  if &status == b"OKAY" {
    return Ok(());
  }
  let message = hex_block(stream, go_on).unwrap_or_default();
  Err(io::Error::other(format!("adb refused: {message}")))
}

fn hex_block(stream: &mut TcpStream, go_on: GoOn) -> io::Result<String> {
  let mut length = [0u8; 4];
  read_exact(stream, &mut length, go_on)?;
  let length = std::str::from_utf8(&length)
    .ok()
    .and_then(|hex| usize::from_str_radix(hex, 16).ok())
    .ok_or_else(|| io::Error::other("the adb server sent a bad length"))?;
  let mut body = vec![0u8; length];
  read_exact(stream, &mut body, go_on)?;
  Ok(String::from_utf8_lossy(&body).into_owned())
}

fn dial(go_on: GoOn) -> io::Result<TcpStream> {
  go_on()?;
  let server = SocketAddr::from((Ipv4Addr::LOCALHOST, SERVER_PORT));
  let stream = TcpStream::connect_timeout(&server, CONNECT_TIMEOUT)?;
  stream.set_nodelay(true)?;
  stream.set_read_timeout(Some(TICK))?;
  stream.set_write_timeout(Some(TICK))?;
  Ok(stream)
}

/// A connection to a service of one emulator.
fn open(serial: &Serial, service: &str, go_on: GoOn) -> io::Result<TcpStream> {
  let mut stream = dial(go_on)?;
  ask(&mut stream, &format!("host:transport:{serial}"), go_on)?;
  ask(&mut stream, service, go_on)?;
  Ok(stream)
}

/// Run a shell command and return all that it prints.
pub fn shell(serial: &Serial, command: &str, go_on: GoOn) -> io::Result<String> {
  shell_within(serial, command, SILENCE, go_on)
}

/// [`shell`] for a command that can be silent for longer.
pub fn shell_within(
  serial: &Serial,
  command: &str,
  silence: Duration,
  go_on: GoOn,
) -> io::Result<String> {
  let mut stream = open(serial, &format!("exec:{command}"), go_on)?;
  let mut out = Vec::new();
  let mut buffer = [0u8; 8 * 1024];
  loop {
    match patient_for(silence, go_on, || stream.read(&mut buffer))? {
      0 => return Ok(String::from_utf8_lossy(&out).into_owned()),
      read => out.extend_from_slice(&buffer[..read]),
    }
  }
}

/// A shell command that runs until [`Running::stop`] or its own end. Its
/// input stays open for as long, so the command can see the end of EmuFleet.
pub struct Running {
  stream: TcpStream,
}

impl Running {
  pub fn start(serial: &Serial, command: &str, go_on: GoOn) -> io::Result<Self> {
    let stream = open(serial, &format!("exec:{command}"), go_on)?;
    stream.set_read_timeout(None)?;
    Ok(Self { stream })
  }

  pub fn output(&self) -> io::Result<TcpStream> {
    self.stream.try_clone()
  }

  pub fn stop(&self) {
    // Closed already is as good.
    let _ = self.stream.shutdown(Shutdown::Both);
  }
}

impl Drop for Running {
  fn drop(&mut self) {
    self.stop();
  }
}

/// What this emulator's adbd can do.
fn features(serial: &Serial, go_on: GoOn) -> io::Result<String> {
  let mut stream = dial(go_on)?;
  ask(
    &mut stream,
    &format!("host-serial:{serial}:features"),
    go_on,
  )?;
  hex_block(&mut stream, go_on)
}

/// Why a file did not get through.
#[derive(Debug)]
pub enum Fault {
  /// Android refused this file. The connection is of no more use, as with
  /// each fault: open a new one.
  Refused(String),
  /// The computer could not read or write this file.
  Computer(io::Error),
  /// The connection is gone, or the caller ended the call.
  Lost(io::Error),
}

impl From<io::Error> for Fault {
  fn from(error: io::Error) -> Self {
    Self::Lost(error)
  }
}

/// adb's file service on one connection.
pub struct Files<S = TcpStream> {
  stream: S,
  /// 64-bit sizes and times, and an error for a path that is not there.
  wide: bool,
}

impl Files {
  pub fn open(serial: &Serial, go_on: GoOn) -> io::Result<Self> {
    let features = features(serial, go_on)?;
    let wide = ["ls_v2", "stat_v2"]
      .iter()
      .all(|wanted| features.split(',').any(|has| has == *wanted));
    Ok(Self {
      stream: open(serial, "sync:", go_on)?,
      wide,
    })
  }
}

impl<S: Read + Write> Files<S> {
  fn request(&mut self, id: &[u8; 4], path: &str, go_on: GoOn) -> io::Result<()> {
    let mut out = Vec::with_capacity(8 + path.len());
    out.extend_from_slice(id);
    out.extend_from_slice(&length(path.len())?);
    out.extend_from_slice(path.as_bytes());
    write_all(&mut self.stream, &out, go_on)
  }

  fn head(&mut self, go_on: GoOn) -> io::Result<([u8; 4], u32)> {
    let mut head = [0u8; 8];
    read_exact(&mut self.stream, &mut head, go_on)?;
    let (id, value) = head.split_at(4);
    Ok((
      id.try_into().unwrap_or_default(),
      u32::from_le_bytes(value.try_into().unwrap_or_default()),
    ))
  }

  fn message(&mut self, length: u32, go_on: GoOn) -> io::Result<String> {
    let mut text = vec![0u8; (length as usize).min(CHUNK)];
    read_exact(&mut self.stream, &mut text, go_on)?;
    Ok(String::from_utf8_lossy(&text).trim().to_string())
  }

  /// Everything directly in a folder. A folder that is not there is empty.
  /// A name that is not text is left out.
  pub fn list(&mut self, path: &str, go_on: GoOn) -> io::Result<Vec<Node>> {
    self.request(if self.wide { b"LIS2" } else { b"LIST" }, path, go_on)?;
    let mut nodes = Vec::new();
    loop {
      let mut id = [0u8; 4];
      read_exact(&mut self.stream, &mut id, go_on)?;
      let (mode, size, time, name, fine) = if self.wide {
        let mut raw = [0u8; 72];
        read_exact(&mut self.stream, &mut raw, go_on)?;
        let stat = Wide::parse(&raw);
        (stat.mode, stat.size, stat.time, stat.tail, stat.error == 0)
      } else {
        let mut raw = [0u8; 16];
        read_exact(&mut self.stream, &mut raw, go_on)?;
        (
          u32_at(&raw, 0),
          u64::from(u32_at(&raw, 4)),
          i64::from(u32_at(&raw, 8)),
          u32_at(&raw, 12),
          true,
        )
      };
      match &id {
        b"DONE" => return Ok(nodes),
        b"DENT" | b"DNT2" => {}
        other => return Err(unexpected(other)),
      }
      let mut raw = vec![0u8; (name as usize).min(CHUNK)];
      read_exact(&mut self.stream, &mut raw, go_on)?;
      if let Ok(name) = String::from_utf8(raw)
        && fine
        && name != "."
        && name != ".."
        && !name.contains('/')
      {
        nodes.push(node(name, mode, size, time));
      }
    }
  }

  /// `lstat` for many paths in one go. `None` for one that is not there.
  pub fn stat(&mut self, paths: &[String], go_on: GoOn) -> io::Result<Vec<Option<Node>>> {
    let mut nodes = Vec::with_capacity(paths.len());
    for some in paths.chunks(256) {
      let mut out = Vec::new();
      for path in some {
        out.extend_from_slice(if self.wide { b"LST2" } else { b"STAT" });
        out.extend_from_slice(&length(path.len())?);
        out.extend_from_slice(path.as_bytes());
      }
      write_all(&mut self.stream, &out, go_on)?;
      for path in some {
        nodes.push(self.stat_answer(path, go_on)?);
      }
    }
    Ok(nodes)
  }

  fn stat_answer(&mut self, path: &str, go_on: GoOn) -> io::Result<Option<Node>> {
    let mut id = [0u8; 4];
    read_exact(&mut self.stream, &mut id, go_on)?;
    let name = || path.rsplit('/').next().unwrap_or(path).to_string();
    match &id {
      b"LST2" => {
        // The same record as a list entry, without the length of the name.
        let mut raw = [0u8; 72];
        read_exact(&mut self.stream, &mut raw[..68], go_on)?;
        let stat = Wide::parse(&raw);
        match stat.error {
          0 => Ok(Some(node(name(), stat.mode, stat.size, stat.time))),
          NOT_FOUND => Ok(None),
          error => Err(io::Error::other(format!(
            "Android could not read a file (error {error})"
          ))),
        }
      }
      b"STAT" => {
        let mut raw = [0u8; 12];
        read_exact(&mut self.stream, &mut raw, go_on)?;
        let mode = u32_at(&raw, 0);
        Ok((mode != 0).then(|| {
          node(
            name(),
            mode,
            u64::from(u32_at(&raw, 4)),
            i64::from(u32_at(&raw, 8)),
          )
        }))
      }
      other => Err(unexpected(other)),
    }
  }

  /// Send a file, without waiting for the answer: [`Files::sent`] reads it.
  /// `moved` gets each number of bytes as it goes. Returns how many went.
  pub fn send(
    &mut self,
    path: &str,
    time: i64,
    from: &mut impl Read,
    moved: &mut dyn FnMut(u64),
    go_on: GoOn,
  ) -> Result<u64, Fault> {
    self.request(b"SEND", &format!("{path},{}", S_IFREG | 0o644), go_on)?;
    let mut piece = vec![0u8; 8 + CHUNK];
    let mut total = 0u64;
    loop {
      let mut filled = 0;
      while filled < CHUNK {
        match from.read(&mut piece[8 + filled..]) {
          Ok(0) => break,
          Ok(read) => filled += read,
          Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
          Err(e) => return Err(Fault::Computer(e)),
        }
      }
      if filled == 0 {
        break;
      }
      piece[..4].copy_from_slice(b"DATA");
      piece[4..8].copy_from_slice(&length(filled)?);
      if let Err(lost) = write_all(&mut self.stream, &piece[..8 + filled], go_on) {
        // adbd hangs up after it said why, for example when it is full.
        return Err(match self.sent(go_on) {
          Err(Fault::Refused(why)) => Fault::Refused(why),
          _ => Fault::Lost(lost),
        });
      }
      go_on()?;
      total += filled as u64;
      moved(filled as u64);
    }
    let mut done = *b"DONE\0\0\0\0";
    let time = u32::try_from(time.max(0)).unwrap_or(u32::MAX);
    done[4..].copy_from_slice(&time.to_le_bytes());
    write_all(&mut self.stream, &done, go_on)?;
    Ok(total)
  }

  /// The answer to one [`Files::send`].
  pub fn sent(&mut self, go_on: GoOn) -> Result<(), Fault> {
    match self.head(go_on)? {
      (id, _) if &id == b"OKAY" => Ok(()),
      (id, length) if &id == b"FAIL" => Err(Fault::Refused(self.message(length, go_on)?)),
      (id, _) => Err(Fault::Lost(unexpected(&id))),
    }
  }

  /// Read a file into `to`. Returns how many bytes came.
  pub fn receive(
    &mut self,
    path: &str,
    to: &mut impl Write,
    moved: &mut dyn FnMut(u64),
    go_on: GoOn,
  ) -> Result<u64, Fault> {
    self.request(b"RECV", path, go_on)?;
    let mut total = 0u64;
    let mut piece = vec![0u8; CHUNK];
    loop {
      match self.head(go_on)? {
        (id, _) if &id == b"DONE" => return Ok(total),
        (id, length) if &id == b"DATA" => {
          let length = length as usize;
          if length > CHUNK {
            return Err(Fault::Lost(io::Error::other("adb sent too large a piece")));
          }
          read_exact(&mut self.stream, &mut piece[..length], go_on)?;
          to.write_all(&piece[..length]).map_err(Fault::Computer)?;
          go_on()?;
          total += length as u64;
          moved(length as u64);
        }
        (id, length) if &id == b"FAIL" => {
          return Err(Fault::Refused(self.message(length, go_on)?));
        }
        (id, _) => return Err(Fault::Lost(unexpected(&id))),
      }
    }
  }
}

/// adb's 64-bit stat record: error, dev, ino, mode, nlink, uid, gid, size,
/// atime, mtime, ctime, and in a list the length of the name.
struct Wide {
  error: u32,
  mode: u32,
  size: u64,
  time: i64,
  tail: u32,
}

impl Wide {
  fn parse(raw: &[u8; 72]) -> Self {
    Self {
      error: u32_at(raw, 0),
      mode: u32_at(raw, 20),
      size: u64_at(raw, 36),
      time: i64::try_from(u64_at(raw, 52)).unwrap_or(0),
      tail: u32_at(raw, 68),
    }
  }
}

fn u32_at(raw: &[u8], at: usize) -> u32 {
  raw
    .get(at..at + 4)
    .and_then(|bytes| bytes.try_into().ok())
    .map(u32::from_le_bytes)
    .unwrap_or(0)
}

fn u64_at(raw: &[u8], at: usize) -> u64 {
  raw
    .get(at..at + 8)
    .and_then(|bytes| bytes.try_into().ok())
    .map(u64::from_le_bytes)
    .unwrap_or(0)
}

fn length(length: usize) -> io::Result<[u8; 4]> {
  u32::try_from(length)
    .map(u32::to_le_bytes)
    .map_err(io::Error::other)
}

fn unexpected(id: &[u8]) -> io::Error {
  io::Error::other(format!(
    "adb answered {:?}",
    String::from_utf8_lossy(id).into_owned()
  ))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::VecDeque;

  /// A connection with its answers written down before.
  struct Script {
    answers: VecDeque<u8>,
    asked: Vec<u8>,
  }

  impl Read for Script {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
      // Three bytes at a time, as a slow connection gives them.
      let mut read = 0;
      while read < buffer.len().min(3) {
        let Some(byte) = self.answers.pop_front() else {
          break;
        };
        buffer[read] = byte;
        read += 1;
      }
      Ok(read)
    }
  }

  impl Write for Script {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
      self.asked.extend_from_slice(bytes);
      Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
      Ok(())
    }
  }

  fn files(wide: bool, answers: &[&[u8]]) -> Files<Script> {
    Files {
      stream: Script {
        answers: answers.concat().into(),
        asked: Vec::new(),
      },
      wide,
    }
  }

  fn wide(
    id: &[u8; 4],
    error: u32,
    mode: u32,
    size: u64,
    time: u64,
    name: Option<&str>,
  ) -> Vec<u8> {
    let mut raw = id.to_vec();
    raw.extend(error.to_le_bytes());
    raw.extend([0; 16]);
    raw.extend(mode.to_le_bytes());
    raw.extend([0; 12]);
    raw.extend(size.to_le_bytes());
    raw.extend([0; 8]);
    raw.extend(time.to_le_bytes());
    raw.extend([0; 8]);
    if let Some(name) = name {
      raw.extend((name.len() as u32).to_le_bytes());
      raw.extend(name.as_bytes());
    }
    raw
  }

  fn narrow(id: &[u8; 4], mode: u32, size: u32, time: u32, name: &str) -> Vec<u8> {
    let mut raw = id.to_vec();
    for value in [mode, size, time, name.len() as u32] {
      raw.extend(value.to_le_bytes());
    }
    raw.extend(name.as_bytes());
    raw
  }

  const FINE: GoOn = &|| Ok(());

  #[test]
  fn a_new_android_lists_with_sizes_above_4_gb() {
    let mut files = files(
      true,
      &[
        &wide(
          b"DNT2",
          0,
          0o100_660,
          5 << 30,
          1_700_000_000,
          Some("ü 1.mp4"),
        ),
        &wide(b"DNT2", 0, 0o040_770, 4096, 9, Some("sub")),
        &wide(b"DONE", 0, 0, 0, 0, Some("")),
      ],
    );
    let nodes = files.list("/sdcard/Computer", FINE).expect("list");
    assert_eq!(nodes.len(), 2);
    assert_eq!((nodes[0].size, nodes[0].time), (5 << 30, 1_700_000_000));
    assert!(nodes[0].file && nodes[1].folder);
    assert_eq!(&files.stream.asked[..4], b"LIS2");
  }

  #[test]
  fn an_old_android_lists_without_the_dot_entries() {
    let mut files = files(
      false,
      &[
        &narrow(b"DENT", 0o040_771, 4096, 1, "."),
        &narrow(b"DENT", 0o040_771, 4096, 1, ".."),
        &narrow(b"DENT", 0o100_660, 3000, 7, "prov.png"),
        &narrow(b"DONE", 0, 0, 0, ""),
      ],
    );
    let nodes = files.list("/sdcard/Computer", FINE).expect("list");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].name, "prov.png");
  }

  #[test]
  fn a_file_that_is_not_there_is_none_and_another_error_is_an_error() {
    let paths = vec!["/sdcard/a".to_string(), "/sdcard/b".to_string()];
    let mut gone = files(
      true,
      &[
        &wide(b"LST2", 0, 0o100_660, 3, 7, None),
        &wide(b"LST2", 2, 0, 0, 0, None),
      ],
    );
    let nodes = gone.stat(&paths, FINE).expect("stat");
    assert_eq!(nodes[0].as_ref().map(|node| node.size), Some(3));
    assert_eq!(nodes[1], None);
    let mut denied = files(true, &[&wide(b"LST2", 13, 0, 0, 0, None)]);
    assert!(denied.stat(&paths[..1], FINE).is_err());
  }

  #[test]
  fn a_send_goes_in_pieces_and_keeps_the_time() {
    let mut files = files(true, &[b"OKAY\0\0\0\0"]);
    let body = vec![7u8; CHUNK + 1];
    let mut seen = 0;
    let sent = files
      .send(
        "/sdcard/x",
        5,
        &mut body.as_slice(),
        &mut |n| seen += n,
        FINE,
      )
      .expect("send");
    files.sent(FINE).expect("answer");
    assert_eq!((sent, seen), (body.len() as u64, body.len() as u64));
    let asked = &files.stream.asked;
    assert!(asked.starts_with(b"SEND\x0f\0\0\0/sdcard/x,33188DATA\0\0\x01\0"));
    assert!(asked.ends_with(b"DATA\x01\0\0\0\x07DONE\x05\0\0\0"));
  }

  #[test]
  fn a_refusal_carries_androids_words() {
    let mut up = files(true, &[b"FAIL\x08\0\0\0No space"]);
    assert!(matches!(up.sent(FINE), Err(Fault::Refused(text)) if text == "No space"));
    let mut down = files(true, &[b"DATA\x02\0\0\0hi", b"FAIL\x04\0\0\0gone"]);
    let mut got = Vec::new();
    let end = down.receive("/sdcard/x", &mut got, &mut |_| {}, FINE);
    assert!(matches!(end, Err(Fault::Refused(text)) if text == "gone"));
  }

  #[test]
  fn a_connection_that_ends_early_is_lost_and_not_a_short_file() {
    let mut files = files(true, &[b"DATA\x05\0\0\0he"]);
    let mut got = Vec::new();
    let end = files.receive("/sdcard/x", &mut got, &mut |_| {}, FINE);
    assert!(matches!(end, Err(Fault::Lost(_))));
  }
}
