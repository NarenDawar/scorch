use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::rcon::Rcon;

const RCON_PORT: u16 = 25575;
const PASSWORD_LEN: usize = 24;

pub fn setup(tools: &Path) -> io::Result<()> {
    let path = properties_path(tools);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let existing = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err),
    };

    let password = existing_password(&existing).unwrap_or_else(generate_password);
    let desired = [
        ("enable-rcon", "true".to_string()),
        ("rcon.port", RCON_PORT.to_string()),
        ("rcon.password", password),
        ("broadcast-rcon-to-ops", "false".to_string()),
        // An empty server stops ticking after 60 s by default, and load
        // functions run on the tick after `/reload`: they would never run.
        ("pause-when-empty-seconds", "0".to_string()),
    ];

    let mut lines: Vec<String> = existing.lines().map(str::to_string).collect();
    let mut seen = vec![false; desired.len()];
    for line in &mut lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, _)) = trimmed.split_once('=') {
            let key = key.trim();
            if let Some(index) = desired.iter().position(|(name, _)| *name == key) {
                *line = format!("{}={}", desired[index].0, desired[index].1);
                seen[index] = true;
            }
        }
    }
    for (index, (key, value)) in desired.iter().enumerate() {
        if !seen[index] {
            lines.push(format!("{key}={value}"));
        }
    }

    let mut text = lines.join("\n");
    text.push('\n');
    fs::write(&path, text)
}

pub struct McServer {
    child: Child,
    rcon: Rcon,
    server_dir: PathBuf,
}

impl McServer {
    pub fn start(tools: &Path) -> io::Result<McServer> {
        setup(tools)?;
        let server_dir = tools.join("server");
        let java = tools.join("jdk25").join("bin").join("java.exe");
        let password = read_property(tools, "rcon.password")?
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "rcon.password is not set in server.properties; run setup first",
                )
            })?;
        let port = read_property(tools, "rcon.port")?
            .and_then(|value| value.parse().ok())
            .unwrap_or(RCON_PORT);

        let mut child = Command::new(&java)
            .args(["-Xmx2G", "-jar", "server.jar", "nogui"])
            .current_dir(&server_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;

        let stdout = child.stdout.take().ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            io::Error::other("server stdout is unavailable")
        })?;

        let (ready_tx, ready_rx) = mpsc::channel();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            let mut announced = false;
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if !announced && line.contains("Done (") {
                    announced = true;
                    let _ = ready_tx.send(());
                }
            }
        });

        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            let now = Instant::now();
            if now >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "timed out waiting for the server to finish starting",
                ));
            }
            let remaining = deadline.saturating_duration_since(now);
            match ready_rx.recv_timeout(remaining.min(Duration::from_millis(250))) {
                Ok(()) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let status = child.wait()?;
                    return Err(io::Error::other(format!(
                        "server exited before it finished starting: {status}"
                    )));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(status) = child.try_wait()? {
                        return Err(io::Error::other(format!(
                            "server exited before it finished starting: {status}"
                        )));
                    }
                }
            }
        }

        let addr = format!("127.0.0.1:{port}");
        let mut last_err = None;
        for _ in 0..40 {
            match Rcon::connect(&addr, &password) {
                Ok(rcon) => {
                    return Ok(McServer {
                        child,
                        rcon,
                        server_dir,
                    });
                }
                Err(err) => {
                    if let Some(status) = child.try_wait()? {
                        return Err(io::Error::other(format!(
                            "server exited before RCON connected: {status}"
                        )));
                    }
                    last_err = Some(err);
                    thread::sleep(Duration::from_millis(250));
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        Err(last_err.unwrap_or_else(|| io::Error::other("RCON connect failed")))
    }

    pub fn cmd(&mut self, c: &str) -> io::Result<String> {
        self.rcon.exec(c)
    }

    pub fn install_pack(&mut self, pack_dir: &Path, name: &str) -> io::Result<()> {
        self.copy_pack(pack_dir, name)?;
        self.reload()
    }

    /// Copies a pack into the world without loading it; call `reload` after the last one.
    pub fn copy_pack(&mut self, pack_dir: &Path, name: &str) -> io::Result<()> {
        let dst = self
            .server_dir
            .join("world")
            .join("datapacks")
            .join(name);
        if dst.exists() {
            if dst.is_dir() {
                fs::remove_dir_all(&dst)?;
            } else {
                fs::remove_file(&dst)?;
            }
        }
        copy_dir_all(pack_dir, &dst)
    }

    /// Reloads all packs and waits until their load functions have run.
    pub fn reload(&mut self) -> io::Result<()> {
        self.rcon.exec("reload")?;
        self.wait_for_tick()
    }

    /// Waits until the server has run a tick, so `#minecraft:load` functions of
    /// packs installed by the last reload have run.
    fn wait_for_tick(&mut self) -> io::Result<()> {
        let start = self.game_time()?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.game_time()? <= start {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the server is not ticking, so load functions did not run",
                ));
            }
            thread::sleep(Duration::from_millis(25));
        }
        Ok(())
    }

    fn game_time(&mut self) -> io::Result<u64> {
        let reply = self.rcon.exec("time query gametime")?;
        reply
            .split_whitespace()
            .find_map(|word| word.parse().ok())
            .ok_or_else(|| io::Error::other(format!("unexpected game time reply `{reply}`")))
    }

    pub fn get_score(&mut self, holder: &str, obj: &str) -> io::Result<Option<i32>> {
        let reply = self
            .rcon
            .exec(&format!("scoreboard players get {holder} {obj}"))?;
        Ok(parse_score_reply(&reply))
    }

    pub fn stop(mut self) -> io::Result<()> {
        let _ = self.rcon.exec("stop");
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(status) = self.child.try_wait()? {
                if status.success() {
                    return Ok(());
                }
                return Err(io::Error::other(format!(
                    "server exited with {status}"
                )));
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "timed out waiting for the server to stop",
                ));
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for McServer {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

pub fn parse_score_reply(reply: &str) -> Option<i32> {
    let mut parts = reply.split_whitespace();
    parts.next()?;
    if parts.next()? != "has" {
        return None;
    }
    parts.next()?.parse().ok()
}

fn properties_path(tools: &Path) -> PathBuf {
    tools.join("server").join("server.properties")
}

fn read_property(tools: &Path, name: &str) -> io::Result<Option<String>> {
    let text = fs::read_to_string(properties_path(tools))?;
    Ok(text.lines().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return None;
        }
        let (key, value) = trimmed.split_once('=')?;
        (key.trim() == name).then(|| value.trim().to_string())
    }))
}

fn existing_password(properties: &str) -> Option<String> {
    properties.lines().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return None;
        }
        let (key, value) = trimmed.split_once('=')?;
        if key.trim() != "rcon.password" {
            return None;
        }
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

fn generate_password() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut out = String::with_capacity(PASSWORD_LEN);
    let mut counter = 0u64;
    while out.len() < PASSWORD_LEN {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(nanos);
        hasher.write_u64(counter);
        let mut value = hasher.finish();
        for _ in 0..10 {
            if out.len() == PASSWORD_LEN {
                break;
            }
            out.push(ALPHABET[(value % ALPHABET.len() as u64) as usize] as char);
            value /= ALPHABET.len() as u64;
        }
        counter += 1;
    }
    out
}

fn copy_dir_all(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_reply_parsing() {
        assert_eq!(parse_score_reply("#r has 285 [test]"), Some(285));
        assert_eq!(
            parse_score_reply("Can't get value of #r for test; none is set"),
            None
        );
    }
}
