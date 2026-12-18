use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub id: i32,
    pub kind: i32,
    pub body: String,
}

pub fn encode_packet(id: i32, kind: i32, body: &str) -> Vec<u8> {
    let len = 4 + 4 + body.len() as i32 + 2;
    let mut out = Vec::with_capacity(4 + len as usize);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(body.as_bytes());
    out.push(0);
    out.push(0);
    out
}

pub fn decode_packet(buf: &[u8]) -> Option<(Packet, usize)> {
    if buf.len() < 4 {
        return None;
    }
    let len = i32::from_le_bytes(buf[0..4].try_into().ok()?);
    if len < 10 {
        return None;
    }
    let total = 4usize.checked_add(len as usize)?;
    if buf.len() < total {
        return None;
    }
    let id = i32::from_le_bytes(buf[4..8].try_into().ok()?);
    let kind = i32::from_le_bytes(buf[8..12].try_into().ok()?);
    let body = String::from_utf8_lossy(&buf[12..total - 2]).into_owned();
    Some((Packet { id, kind, body }, total))
}

pub struct Rcon {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl Rcon {
    pub fn connect(addr: &str, password: &str) -> io::Result<Rcon> {
        let stream = TcpStream::connect(addr)?;
        let _ = stream.set_nodelay(true);
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        stream.set_write_timeout(Some(Duration::from_secs(30)))?;
        let mut rcon = Rcon {
            stream,
            buf: Vec::new(),
        };
        rcon.send(1, 3, password)?;
        let reply = rcon.read_packet()?;
        if reply.id == -1 || reply.id != 1 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "RCON authentication failed",
            ));
        }
        Ok(rcon)
    }

    pub fn exec(&mut self, cmd: &str) -> io::Result<String> {
        self.send(2, 2, cmd)?;
        let reply = self.read_packet()?;
        if reply.id == -1 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "RCON command was not authenticated",
            ));
        }
        Ok(reply.body)
    }

    fn send(&mut self, id: i32, kind: i32, body: &str) -> io::Result<()> {
        self.stream.write_all(&encode_packet(id, kind, body))?;
        self.stream.flush()
    }

    fn read_packet(&mut self) -> io::Result<Packet> {
        loop {
            if let Some((packet, used)) = decode_packet(&self.buf) {
                self.buf.drain(..used);
                return Ok(packet);
            }
            let mut chunk = [0u8; 4096];
            let n = self.stream.read(&mut chunk)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "RCON connection closed",
                ));
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_login_packet() {
        let p = encode_packet(7, 3, "pw");
        assert_eq!(&p[0..4], &(4 + 4 + 2 + 2i32).to_le_bytes());
        assert_eq!(&p[4..8], &7i32.to_le_bytes());
        assert_eq!(&p[8..12], &3i32.to_le_bytes());
        assert_eq!(&p[12..], b"pw\0\0");
    }

    #[test]
    fn decode_roundtrip_and_partial() {
        let p = encode_packet(1, 0, "hello");
        assert_eq!(decode_packet(&p[..5]), None);
        let (pk, used) = decode_packet(&p).unwrap();
        assert_eq!(
            (pk.id, pk.kind, pk.body.as_str(), used),
            (1, 0, "hello", p.len())
        );
    }
}
