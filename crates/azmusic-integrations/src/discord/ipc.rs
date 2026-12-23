// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! How Discord is talked to: its local socket.
//!
//! A running Discord listens on a Unix socket named `discord-ipc-0` (up to
//! `-9` when the lower numbers are taken) in the user's runtime directory.
//! Vesktop and arRPC offer the same socket and speak the same way, so one
//! transport reaches all three.
//!
//! What travels over it is frames: eight bytes of header, an opcode and a
//! length as little-endian 32-bit numbers, then that many bytes of JSON.
//! The first frame is a handshake naming the Discord application; Discord
//! answers with a `READY` event, and from then on commands go as ordinary
//! frames.
//!
//! Written against Discord's developer documentation ("RPC over IPC") and
//! compared with the `discord-rich-presence` crate and arRPC's own server,
//! in December 2026. Nothing here is asked of the network.

use std::ffi::OsString;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// The first frame from a client: which application it is.
pub const OP_HANDSHAKE: u32 = 0;
/// A command, an answer or an event.
pub const OP_FRAME: u32 = 1;
/// Either side is ending the conversation.
pub const OP_CLOSE: u32 = 2;
/// "Are you there?" The answer is a pong with the same contents.
pub const OP_PING: u32 = 3;
/// The answer to a ping.
pub const OP_PONG: u32 = 4;

/// The longest frame taken from Discord. Its largest, the `READY` event,
/// is a kilobyte or two; a length beyond this is not a frame but a sign
/// that something else is on the socket.
pub const MAX_PAYLOAD: usize = 64 * 1024;

/// How long connecting, a write, the handshake's answer or the rest of a
/// frame that has begun may take. Discord answers in milliseconds.
const PATIENCE: Duration = Duration::from_secs(5);

/// How long hanging up waits for Discord to hang up too.
const LINGER: Duration = Duration::from_millis(250);

/// The sockets Discord may have, `discord-ipc-0` to `-9`.
const SOCKETS: std::ops::Range<u8> = 0..10;

/// Where under a runtime directory the socket is: at the top for a Discord
/// installed the ordinary way, and in a folder of its own for one that
/// runs shut in (Flatpak and Snap). The list is that of the
/// `discord-rich-presence` crate.
const SUBFOLDERS: [&str; 9] = [
    "",
    "app/com.discordapp.Discord",
    "app/com.discordapp.DiscordCanary",
    "app/dev.vencord.Vesktop",
    ".flatpak/com.discordapp.Discord/xdg-run",
    ".flatpak/com.discordapp.DiscordCanary/xdg-run",
    ".flatpak/dev.vencord.Vesktop/xdg-run",
    "snap.discord-canary",
    "snap.discord",
];

/// The variables that name a folder Discord puts its socket in, in the
/// order Discord itself looks at them.
const FOLDER_VARIABLES: [&str; 4] = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"];

/// Where Discord puts its socket when none of the variables is set.
const LAST_RESORT: &str = "/tmp";

/// Why talking to Discord failed.
#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    /// No Discord is running, as far as its sockets say.
    #[error("no Discord was found")]
    NotFound,
    /// The other end went away.
    #[error("Discord closed the connection")]
    Closed,
    /// The other end said it was ending the conversation, and why.
    #[error("Discord refused: {message} (code {code})")]
    Refused {
        /// Discord's number for the reason; 4000 is an application id it
        /// does not know.
        code: i64,
        /// Its words for it.
        message: String,
    },
    /// A frame with a length no frame has.
    #[error("a frame of {0} bytes is more than Discord sends")]
    TooLarge(u32),
    /// Nothing came in the time allowed.
    #[error("Discord did not answer in time")]
    TimedOut,
    /// Something other than what the conversation allows at that point.
    #[error("Discord sent something unexpected")]
    Unexpected,
    /// The socket failed.
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// One frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// What kind it is: one of the `OP_` numbers.
    pub opcode: u32,
    /// Its contents, which are JSON for every kind Discord documents.
    pub payload: Vec<u8>,
}

impl Frame {
    /// A frame holding `payload` as JSON.
    pub fn json(opcode: u32, payload: &Value) -> Self {
        Self {
            opcode,
            payload: payload.to_string().into_bytes(),
        }
    }

    /// The contents as JSON, or `None` when they are not.
    pub fn value(&self) -> Option<Value> {
        serde_json::from_slice(&self.payload).ok()
    }

    /// The bytes that go over the socket.
    pub fn encode(&self) -> Result<Vec<u8>, IpcError> {
        let length = u32::try_from(self.payload.len())
            .ok()
            .filter(|_| self.payload.len() <= MAX_PAYLOAD)
            .ok_or(IpcError::TooLarge(u32::MAX))?;
        let mut bytes = Vec::with_capacity(8 + self.payload.len());
        bytes.extend_from_slice(&self.opcode.to_le_bytes());
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.extend_from_slice(&self.payload);
        Ok(bytes)
    }
}

/// Reads one frame. Waits for as long as it takes for one to begin, and
/// then no longer than [`PATIENCE`] for the rest of it.
///
/// Not safe to give up on half-way: what was read of a frame is lost with
/// the future. [`Connection`] reads in a task of its own for that reason.
pub async fn read_frame<R>(reader: &mut R) -> Result<Frame, IpcError>
where
    R: AsyncRead + Unpin,
{
    let mut header = [0u8; 8];
    // The first byte may be a long time coming: an idle connection.
    let begun = reader.read(&mut header[..1]).await?;
    if begun == 0 {
        return Err(IpcError::Closed);
    }
    let rest = async {
        reader.read_exact(&mut header[1..]).await?;
        let [o0, o1, o2, o3, l0, l1, l2, l3] = header;
        let opcode = u32::from_le_bytes([o0, o1, o2, o3]);
        let length = u32::from_le_bytes([l0, l1, l2, l3]);
        if length as usize > MAX_PAYLOAD {
            return Err(IpcError::TooLarge(length));
        }
        let mut payload = vec![0u8; length as usize];
        reader.read_exact(&mut payload).await?;
        Ok(Frame { opcode, payload })
    };
    match tokio::time::timeout(PATIENCE, rest).await {
        Ok(Err(IpcError::Io(error))) if error.kind() == io::ErrorKind::UnexpectedEof => {
            Err(IpcError::Closed)
        }
        Ok(frame) => frame,
        Err(_) => Err(IpcError::TimedOut),
    }
}

/// Writes one frame, in no longer than [`PATIENCE`].
pub async fn write_frame<W>(writer: &mut W, frame: &Frame) -> Result<(), IpcError>
where
    W: AsyncWrite + Unpin,
{
    let bytes = frame.encode()?;
    let write = async {
        writer.write_all(&bytes).await?;
        writer.flush().await
    };
    match tokio::time::timeout(PATIENCE, write).await {
        Ok(done) => Ok(done?),
        Err(_) => Err(IpcError::TimedOut),
    }
}

/// The folders this process's environment says Discord's socket may be
/// in, in the order to look. The one place the real environment is read.
pub fn socket_dirs() -> Vec<PathBuf> {
    socket_dirs_from(|name| std::env::var_os(name))
}

/// The folders to look in, given a way to read a variable: each of
/// Discord's variables that names an absolute path, then `/tmp`.
pub fn socket_dirs_from(variable: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let named = FOLDER_VARIABLES
        .iter()
        .filter_map(|name| variable(name))
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute());
    for dir in named.chain([PathBuf::from(LAST_RESORT)]) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// The sockets under `dirs` that could be Discord's, in the order to try
/// them: by folder, then by number, so the Discord that started first is
/// the one found first.
///
/// Only a socket that belongs to the user is listed. The runtime
/// directory is theirs alone, but the temporary one is everybody's, and
/// what plays is not for whoever left a socket there.
pub fn candidates(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let me = std::fs::metadata("/proc/self").map(|meta| meta.uid()).ok();
    let mut found = Vec::new();
    for dir in dirs {
        for number in SOCKETS {
            for subfolder in SUBFOLDERS {
                let path = dir.join(subfolder).join(format!("discord-ipc-{number}"));
                if is_my_socket(&path, me) && !found.contains(&path) {
                    found.push(path);
                }
            }
        }
    }
    found
}

fn is_my_socket(path: &Path, me: Option<u32>) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.file_type().is_socket() && me.is_none_or(|me| meta.uid() == me))
}

/// A conversation with Discord, past the handshake.
pub struct Connection {
    writer: Box<dyn AsyncWrite + Send + Unpin>,
    /// What Discord sends, read by a task of its own. Closed when the
    /// connection is gone or what arrived was not a frame.
    frames: mpsc::Receiver<Frame>,
    reader: JoinHandle<()>,
    path: PathBuf,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl Connection {
    /// Finds a Discord among `sockets` and introduces `application_id` to
    /// it. The first that answers the handshake is the one.
    ///
    /// [`IpcError::NotFound`] when there is no socket or nothing is
    /// behind any (a socket outlives a Discord that crashed); what
    /// Discord said, when one answered and refused.
    pub async fn open(sockets: &[PathBuf], application_id: &str) -> Result<Self, IpcError> {
        let mut refusal = None;
        for path in sockets {
            let attempt = async {
                let stream = match tokio::time::timeout(PATIENCE, UnixStream::connect(path)).await {
                    Ok(stream) => stream?,
                    Err(_) => return Err(IpcError::TimedOut),
                };
                Self::over(stream, application_id, path).await
            };
            match attempt.await {
                Ok(connection) => return Ok(connection),
                Err(error) => {
                    tracing::debug!(socket = %path.display(), %error, "not a Discord to talk to");
                    if matches!(error, IpcError::Refused { .. }) {
                        refusal = Some(error);
                    }
                }
            }
        }
        Err(refusal.unwrap_or(IpcError::NotFound))
    }

    /// Introduces `application_id` over a stream that is already open,
    /// and waits for Discord to say it is ready. `path` is where the
    /// stream leads, for the log.
    pub async fn over<S>(stream: S, application_id: &str, path: &Path) -> Result<Self, IpcError>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (mut reader, mut writer) = tokio::io::split(stream);
        let hello = json!({ "v": 1, "client_id": application_id });
        write_frame(&mut writer, &Frame::json(OP_HANDSHAKE, &hello)).await?;

        // Discord answers with its READY event, or with a close frame
        // saying why not.
        let answer = async {
            loop {
                let frame = read_frame(&mut reader).await?;
                match frame.opcode {
                    OP_FRAME => {
                        let ready = frame.value().is_some_and(|value| value["evt"] == "READY");
                        return if ready {
                            Ok(())
                        } else {
                            Err(IpcError::Unexpected)
                        };
                    }
                    OP_PING => {
                        let pong = Frame {
                            opcode: OP_PONG,
                            payload: frame.payload,
                        };
                        write_frame(&mut writer, &pong).await?;
                    }
                    OP_CLOSE => return Err(refusal(&frame)),
                    _ => return Err(IpcError::Unexpected),
                }
            }
        };
        match tokio::time::timeout(PATIENCE, answer).await {
            Ok(answer) => answer?,
            Err(_) => return Err(IpcError::TimedOut),
        }

        let (sender, frames) = mpsc::channel(8);
        let reader = tokio::spawn(async move {
            loop {
                match read_frame(&mut reader).await {
                    Ok(frame) => {
                        if sender.send(frame).await.is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        tracing::debug!(%error, "the connection to Discord ended");
                        break;
                    }
                }
            }
        });
        Ok(Self {
            writer: Box::new(writer),
            frames,
            reader,
            path: path.to_owned(),
        })
    }

    /// The socket this is a conversation over.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Sends a command.
    pub async fn send(&mut self, command: &Value) -> Result<(), IpcError> {
        write_frame(&mut self.writer, &Frame::json(OP_FRAME, command)).await
    }

    /// Answers a ping with its own contents.
    pub async fn pong(&mut self, ping: Frame) -> Result<(), IpcError> {
        let pong = Frame {
            opcode: OP_PONG,
            payload: ping.payload,
        };
        write_frame(&mut self.writer, &pong).await
    }

    /// The next frame from Discord, or `None` once the connection is
    /// gone. Safe to give up on and call again.
    pub async fn next(&mut self) -> Option<Frame> {
        self.frames.recv().await
    }

    /// Says goodbye and hangs up. What was sent before is read by Discord
    /// first.
    ///
    /// Discord hangs up in answer, and that is waited for a moment, with
    /// whatever it still had to say read and dropped: a socket closed
    /// with words unread tells the other end the connection broke, not
    /// that it ended.
    pub async fn close(mut self) {
        let _ = write_frame(&mut self.writer, &Frame::json(OP_CLOSE, &json!({}))).await;
        let _ = self.writer.shutdown().await;
        let ended = async { while self.frames.recv().await.is_some() {} };
        let _ = tokio::time::timeout(LINGER, ended).await;
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

/// What a close frame says, as an error.
pub fn refusal(frame: &Frame) -> IpcError {
    let value = frame.value().unwrap_or(Value::Null);
    IpcError::Refused {
        code: value["code"].as_i64().unwrap_or(0),
        message: value["message"]
            .as_str()
            .unwrap_or("no reason given")
            .chars()
            .take(200)
            .collect(),
    }
}

#[cfg(test)]
pub(crate) mod testing {
    //! A folder for a test's sockets.

    use std::path::{Path, PathBuf};

    /// The longest temporary folder a test's sockets still fit under: a
    /// Unix socket's path may be 107 bytes, and the folders Discord's
    /// packaged builds use take most of that.
    const LONGEST_BASE: usize = 24;

    /// A directory under the system's temporary one, removed on drop.
    #[derive(Debug)]
    pub(crate) struct Scratch(PathBuf);

    impl Scratch {
        pub(crate) fn new(name: &str) -> Self {
            // A long `TMPDIR` (a sandbox's, a CI runner's) would make every
            // socket path too long to bind, so `/tmp` stands in for it.
            let mut base = std::env::temp_dir();
            if base.as_os_str().len() > LONGEST_BASE {
                base = PathBuf::from("/tmp");
            }
            let path = base.join(format!("azd-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("creates the scratch folder");
            Self(path)
        }

        pub(crate) fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::duplex;
    use tokio::net::UnixListener;

    use super::testing::Scratch;
    use super::*;

    #[tokio::test]
    async fn a_frame_survives_the_trip() {
        let (mut near, mut far) = duplex(1024);
        let sent = Frame::json(OP_FRAME, &json!({ "cmd": "SET_ACTIVITY", "nonce": "1" }));
        write_frame(&mut near, &sent).await.expect("writes");
        write_frame(&mut near, &Frame::json(OP_PING, &json!(7)))
            .await
            .expect("writes");
        let got = read_frame(&mut far).await.expect("reads");
        assert_eq!(got, sent);
        assert_eq!(got.value().expect("is json")["cmd"], "SET_ACTIVITY");
        let ping = read_frame(&mut far).await.expect("reads");
        assert_eq!((ping.opcode, ping.value()), (OP_PING, Some(json!(7))));
    }

    #[test]
    fn the_header_is_as_discord_documents_it() {
        // Discord's own example: opcode 0, then the length, both
        // little-endian, then the JSON.
        let hello = Frame {
            opcode: OP_HANDSHAKE,
            payload: br#"{"v":1,"client_id":"123456789012345678"}"#.to_vec(),
        };
        let bytes = hello.encode().expect("encodes");
        assert_eq!(bytes[..8], [0, 0, 0, 0, 40, 0, 0, 0]);
        assert_eq!(&bytes[8..], hello.payload);
    }

    #[tokio::test]
    async fn a_frame_in_pieces_is_put_together() {
        let (mut near, mut far) = duplex(1024);
        let bytes = Frame::json(OP_FRAME, &json!({ "evt": "READY" }))
            .encode()
            .expect("encodes");
        let reading = tokio::spawn(async move { read_frame(&mut far).await });
        for piece in bytes.chunks(3) {
            near.write_all(piece).await.expect("writes");
            tokio::task::yield_now().await;
        }
        let frame = reading.await.expect("ran").expect("reads");
        assert_eq!(frame.value().expect("is json")["evt"], "READY");
    }

    #[tokio::test]
    async fn a_connection_that_ends_is_said_to_have_closed() {
        // Before a frame.
        let (near, mut far) = duplex(1024);
        drop(near);
        assert!(matches!(read_frame(&mut far).await, Err(IpcError::Closed)));
        // In the middle of a header, and in the middle of the contents.
        for cut in [5, 11] {
            let (mut near, mut far) = duplex(1024);
            let bytes = Frame::json(OP_FRAME, &json!({ "evt": "READY" }))
                .encode()
                .expect("encodes");
            near.write_all(&bytes[..cut]).await.expect("writes");
            drop(near);
            assert!(matches!(read_frame(&mut far).await, Err(IpcError::Closed)));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_frame_that_never_finishes_is_given_up_on() {
        let (mut near, mut far) = duplex(1024);
        near.write_all(&[1, 0, 0, 0, 200, 0, 0, 0, b'{'])
            .await
            .expect("writes");
        assert!(matches!(
            read_frame(&mut far).await,
            Err(IpcError::TimedOut)
        ));
        // Held to the end, so the read did not simply see the end.
        drop(near);
    }

    #[tokio::test]
    async fn a_length_no_frame_has_is_refused_unread() {
        let (mut near, mut far) = duplex(1024);
        let mut bytes = OP_FRAME.to_le_bytes().to_vec();
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        near.write_all(&bytes).await.expect("writes");
        assert!(matches!(
            read_frame(&mut far).await,
            Err(IpcError::TooLarge(u32::MAX))
        ));
        // One byte over is over.
        let over = u32::try_from(MAX_PAYLOAD + 1).expect("fits");
        let mut bytes = OP_FRAME.to_le_bytes().to_vec();
        bytes.extend_from_slice(&over.to_le_bytes());
        near.write_all(&bytes).await.expect("writes");
        assert!(matches!(
            read_frame(&mut far).await,
            Err(IpcError::TooLarge(length)) if length == over
        ));
        // And nothing that long is sent either.
        let long = Frame {
            opcode: OP_FRAME,
            payload: vec![b' '; MAX_PAYLOAD + 1],
        };
        assert!(matches!(long.encode(), Err(IpcError::TooLarge(_))));
    }

    #[test]
    fn the_folders_come_from_the_variables_in_discords_order() {
        let environment = |name: &str| match name {
            "XDG_RUNTIME_DIR" => Some(OsString::from("/run/user/1000")),
            "TMPDIR" => Some(OsString::from("/var/tmp/mine")),
            // Not absolute: ignored. The same folder twice: once.
            "TMP" => Some(OsString::from("relative")),
            "TEMP" => Some(OsString::from("/run/user/1000")),
            _ => None,
        };
        assert_eq!(
            socket_dirs_from(environment),
            [
                PathBuf::from("/run/user/1000"),
                PathBuf::from("/var/tmp/mine"),
                PathBuf::from("/tmp")
            ]
        );
        assert_eq!(socket_dirs_from(|_| None), [PathBuf::from("/tmp")]);
    }

    #[tokio::test]
    async fn sockets_are_found_where_each_kind_of_discord_puts_them() {
        let scratch = Scratch::new("search");
        let runtime = scratch.path().join("run");
        let temporary = scratch.path().join("tmp");
        let flatpak = runtime.join("app/com.discordapp.Discord");
        let vesktop = runtime.join(".flatpak/dev.vencord.Vesktop/xdg-run");
        for dir in [&runtime, &temporary, &flatpak, &vesktop] {
            std::fs::create_dir_all(dir).expect("creates");
        }
        assert!(candidates(&[runtime.clone(), temporary.clone()]).is_empty());

        // Kept: a socket goes when its listener does not, but these do.
        let _listeners = [
            UnixListener::bind(temporary.join("discord-ipc-0")).expect("binds"),
            UnixListener::bind(vesktop.join("discord-ipc-0")).expect("binds"),
            UnixListener::bind(flatpak.join("discord-ipc-1")).expect("binds"),
            UnixListener::bind(runtime.join("discord-ipc-3")).expect("binds"),
            // Not Discord's: another name, and a number past the last.
            UnixListener::bind(runtime.join("discord-ipc")).expect("binds"),
            UnixListener::bind(runtime.join("discord-ipc-10")).expect("binds"),
        ];
        // A file of the right name is not a socket.
        std::fs::write(runtime.join("discord-ipc-0"), "").expect("writes");

        let dirs = [
            runtime.clone(),
            scratch.path().join("missing"),
            temporary.clone(),
            runtime.clone(),
        ];
        assert_eq!(
            candidates(&dirs),
            [
                vesktop.join("discord-ipc-0"),
                flatpak.join("discord-ipc-1"),
                runtime.join("discord-ipc-3"),
                temporary.join("discord-ipc-0"),
            ]
        );
    }

    /// Answers one connection as Discord does, then gives it to the test.
    async fn greet(listener: &UnixListener) -> (UnixStream, Value) {
        let (mut stream, _) = listener.accept().await.expect("accepts");
        let hello = read_frame(&mut stream).await.expect("reads");
        assert_eq!(hello.opcode, OP_HANDSHAKE);
        let ready = json!({ "cmd": "DISPATCH", "evt": "READY", "data": { "v": 1 } });
        write_frame(&mut stream, &Frame::json(OP_FRAME, &ready))
            .await
            .expect("writes");
        (stream, hello.value().expect("is json"))
    }

    #[tokio::test]
    async fn a_conversation_from_hello_to_goodbye() {
        let scratch = Scratch::new("talk");
        let path = scratch.path().join("discord-ipc-0");
        let listener = UnixListener::bind(&path).expect("binds");
        let sockets = candidates(&[scratch.path().to_owned()]);

        let (connection, (mut discord, hello)) =
            tokio::join!(Connection::open(&sockets, "42"), greet(&listener));
        let mut connection = connection.expect("connects");
        assert_eq!(hello, json!({ "v": 1, "client_id": "42" }));
        assert_eq!(connection.path(), path);

        connection
            .send(&json!({ "cmd": "SET_ACTIVITY" }))
            .await
            .expect("sends");
        let command = read_frame(&mut discord).await.expect("reads");
        assert_eq!(
            (command.opcode, command.value()),
            (OP_FRAME, Some(json!({ "cmd": "SET_ACTIVITY" })))
        );

        // A ping is answered with what it carried.
        write_frame(&mut discord, &Frame::json(OP_PING, &json!({ "n": 9 })))
            .await
            .expect("writes");
        let ping = connection.next().await.expect("arrives");
        assert_eq!(ping.opcode, OP_PING);
        connection.pong(ping).await.expect("answers");
        let pong = read_frame(&mut discord).await.expect("reads");
        assert_eq!(
            (pong.opcode, pong.value()),
            (OP_PONG, Some(json!({ "n": 9 })))
        );

        connection.close().await;
        let bye = read_frame(&mut discord).await.expect("reads");
        assert_eq!(bye.opcode, OP_CLOSE);
        assert!(matches!(
            read_frame(&mut discord).await,
            Err(IpcError::Closed)
        ));
    }

    #[tokio::test]
    async fn a_discord_that_goes_away_ends_the_conversation() {
        let scratch = Scratch::new("gone");
        let listener = UnixListener::bind(scratch.path().join("discord-ipc-0")).expect("binds");
        let sockets = candidates(&[scratch.path().to_owned()]);
        let (connection, (discord, _)) =
            tokio::join!(Connection::open(&sockets, "42"), greet(&listener));
        let mut connection = connection.expect("connects");
        drop(discord);
        assert_eq!(connection.next().await, None);
    }

    #[tokio::test]
    async fn a_refusal_is_passed_on_and_a_dead_socket_is_passed_over() {
        let scratch = Scratch::new("refused");
        // Nothing listens behind the first socket any more.
        let dead = scratch.path().join("discord-ipc-0");
        drop(UnixListener::bind(&dead).expect("binds"));
        assert!(dead.exists(), "the socket outlives its listener");
        let sockets = candidates(&[scratch.path().to_owned()]);
        assert!(matches!(
            Connection::open(&sockets, "42").await,
            Err(IpcError::NotFound)
        ));
        assert!(matches!(
            Connection::open(&[], "42").await,
            Err(IpcError::NotFound)
        ));

        // The second answers, and does not know the application.
        let listener = UnixListener::bind(scratch.path().join("discord-ipc-1")).expect("binds");
        let sockets = candidates(&[scratch.path().to_owned()]);
        assert_eq!(sockets.len(), 2);
        let refuse = async {
            let (mut stream, _) = listener.accept().await.expect("accepts");
            let _hello = read_frame(&mut stream).await.expect("reads");
            let no = json!({ "code": 4000, "message": "Invalid Client ID" });
            write_frame(&mut stream, &Frame::json(OP_CLOSE, &no))
                .await
                .expect("writes");
        };
        let (answer, ()) = tokio::join!(Connection::open(&sockets, "42"), refuse);
        match answer {
            Err(IpcError::Refused { code, message }) => {
                assert_eq!((code, message.as_str()), (4000, "Invalid Client ID"));
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn something_that_is_not_discord_is_given_up_on() {
        // In memory, so the paused clock decides and not the machine.
        let nowhere = Path::new("memory");
        // It takes the connection and says nothing.
        let (near, mut far) = duplex(1024);
        let began = tokio::time::Instant::now();
        let answer = Connection::over(near, "42", nowhere).await;
        assert!(matches!(answer, Err(IpcError::TimedOut)), "{answer:?}");
        assert_eq!(began.elapsed(), PATIENCE);
        let hello = read_frame(&mut far).await.expect("the handshake was sent");
        assert_eq!(hello.opcode, OP_HANDSHAKE);

        // It answers with something that is not a frame at all.
        let (near, mut far) = duplex(1024);
        far.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n")
            .await
            .expect("writes");
        let answer = Connection::over(near, "42", nowhere).await;
        assert!(matches!(answer, Err(IpcError::TooLarge(_))), "{answer:?}");

        // It answers with a frame that is not the READY event.
        let (near, mut far) = duplex(1024);
        let other = json!({ "cmd": "DISPATCH", "evt": "ERROR", "data": {} });
        write_frame(&mut far, &Frame::json(OP_FRAME, &other))
            .await
            .expect("writes");
        let answer = Connection::over(near, "42", nowhere).await;
        assert!(matches!(answer, Err(IpcError::Unexpected)), "{answer:?}");

        // It pings first, which is answered, and then is ready.
        let (near, mut far) = duplex(1024);
        write_frame(&mut far, &Frame::json(OP_PING, &json!(1)))
            .await
            .expect("writes");
        let ready = json!({ "cmd": "DISPATCH", "evt": "READY", "data": { "v": 1 } });
        write_frame(&mut far, &Frame::json(OP_FRAME, &ready))
            .await
            .expect("writes");
        let connection = Connection::over(near, "42", nowhere)
            .await
            .expect("connects");
        let _hello = read_frame(&mut far).await.expect("reads");
        let pong = read_frame(&mut far).await.expect("reads");
        assert_eq!((pong.opcode, pong.value()), (OP_PONG, Some(json!(1))));
        drop(connection);
    }
}
