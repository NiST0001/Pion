use std::{io::{Read, Write}, path::Path, process::{Child, ChildStdin, Command, Stdio}, sync::mpsc::{self, Receiver}, thread::{self, JoinHandle}, time::{Duration, Instant}};

const READY: &str = "{\"type\":\"ready\",\"version\":1,\"agentEnabled\":false,\"mode\":\"diagnostics\"}";
const STOPPED: &str = "{\"type\":\"stopped\",\"version\":1}";
const HELLO: &str = "{\"type\":\"hello\",\"version\":1}";
const SHUTDOWN: &str = "{\"type\":\"shutdown\",\"version\":1}";

pub struct Sidecar {
    child: Child,
    input: Option<ChildStdin>,
    events: Receiver<Result<Option<String>, String>>,
    reader: Option<JoinHandle<()>>,
    finished: bool,
}

fn frame(writer: &mut impl Write, text: &str) -> Result<(), String> {
    writer.write_all(&(text.len() as u32).to_be_bytes()).and_then(|_| writer.write_all(text.as_bytes()))
        .and_then(|_| writer.flush()).map_err(|e| format!("sidecar write: {e}"))
}

impl Sidecar {
    pub fn start(node: &Path, entry: &Path) -> Result<Self, String> {
        if !node.is_absolute() || !entry.is_absolute() || !node.is_file() || !entry.is_file() {
            return Err("Node and sidecar must be explicit absolute file paths".into());
        }
        // No inherited NODE_OPTIONS, SDK roots, auth or desktop control handles.
        let mut command = Command::new(node);
        command.arg(entry).env_clear();
        // Windows needs the system directory to initialize Node's random source.
        #[cfg(windows)]
        command.envs(std::env::var_os("SystemRoot").map(|root| ("SystemRoot", root)));
        let child = command
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()
            .map_err(|e| format!("sidecar spawn: {e}"))?;
        let mut this = Self { child, input: None, events: mpsc::channel().1, reader: None, finished: false };
        this.input = this.child.stdin.take();
        let mut output = this.child.stdout.take().ok_or("sidecar stdout missing")?;
        let (tx, rx) = mpsc::sync_channel(4);
        this.events = rx;
        this.reader = Some(thread::spawn(move || {
            let read = |output: &mut std::process::ChildStdout| -> Result<Option<String>, String> {
                let mut header = [0u8; 4];
                match output.read(&mut header[..1]) {
                    Ok(0) => return Ok(None),
                    Ok(_) => {},
                    Err(e) => return Err(format!("sidecar read: {e}")),
                }
                output.read_exact(&mut header[1..]).map_err(|_| "truncated sidecar frame")?;
                let length = u32::from_be_bytes(header) as usize;
                if length == 0 || length > 4096 { return Err("invalid sidecar frame size".into()); }
                let mut bytes = vec![0; length];
                output.read_exact(&mut bytes).map_err(|_| "truncated sidecar payload")?;
                String::from_utf8(bytes).map(Some).map_err(|_| "invalid sidecar UTF-8".into())
            };
            loop {
                let event = read(&mut output);
                let done = !matches!(event, Ok(Some(_)));
                // Saturation is a terminal protocol error, never an unbounded queue.
                if tx.try_send(event).is_err() || done { break; }
            }
        }));
        frame(this.input.as_mut().ok_or("sidecar stdin missing")?, HELLO)?;
        if this.next()? != Some(READY.into()) { return Err("sidecar bootstrap mismatch".into()); }
        Ok(this)
    }

    fn next(&self) -> Result<Option<String>, String> {
        self.events.recv_timeout(Duration::from_secs(5)).map_err(|_| "sidecar response missing or timed out".to_string())?
    }

    pub fn shutdown(&mut self) -> Result<(), String> {
        if self.finished { return Ok(()); }
        frame(self.input.as_mut().ok_or("sidecar stdin missing")?, SHUTDOWN)?;
        if self.next()? != Some(STOPPED.into()) { return Err("sidecar stop acknowledgement mismatch".into()); }
        self.input.take();
        if self.next()?.is_some() { return Err("sidecar output after shutdown".into()); }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match self.child.try_wait().map_err(|e| e.to_string())? {
                Some(status) => {
                    if let Some(reader) = self.reader.take() { reader.join().map_err(|_| "sidecar reader panicked")?; }
                    if !status.success() { return Err(format!("sidecar exited with {status}")); }
                    self.finished = true;
                    eprintln!("[oneiron-native] sidecar stopped; process exit and stdout close observed");
                    return Ok(());
                },
                None if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                None => return Err("sidecar exit remains unknown".into()),
            }
        }
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        if self.finished { return; }
        // Diagnostics owns no persisted writers or descendant workers. On failure
        // terminate this exact child, wait its actual exit, then join its stdout reader.
        self.input.take();
        let _ = self.child.kill();
        if self.child.wait().is_ok() {
            if let Some(reader) = self.reader.take() { let _ = reader.join(); }
        }
    }
}
