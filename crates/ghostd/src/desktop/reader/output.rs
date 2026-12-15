//! No chat session, spoken-markdown filter, captions, notifications or logs.
//! Each utterance owns its fallback connection. Never interrupt Orca with
//! STOP ALL or let a line of app text become an SSIP command.
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::time::{sleep, timeout};
use zbus::Connection;

use super::Daemon;
use crate::daemon::lock;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Channels {
    #[default]
    Auto,
    Audio,
    Visual,
    Both,
}

pub(super) trait Output {
    async fn display(&mut self, line: &str) -> bool;
    async fn kokoro(&mut self, line: &str, slow: bool) -> bool;
    async fn dispatcher(&mut self, line: &str, slow: bool) -> bool;

    async fn deliver(&mut self, mut line: &str, channels: Channels, slow: bool) -> bool {
        while !line.is_empty() {
            // Keep menus, spelling and offline help legible too. Only the
            // current page crosses into Shell. Leave the last one visible.
            let end = line
                .char_indices()
                .nth(128)
                .map_or(line.len(), |(limit, _)| {
                    line[..limit]
                        .rfind(char::is_whitespace)
                        .filter(|&i| i > 0)
                        .unwrap_or(limit)
                });
            let (part, rest) = line.split_at(end);
            line = rest.trim_start();
            let shown =
                matches!(channels, Channels::Visual | Channels::Both) && self.display(part).await;
            if channels != Channels::Visual
                && (self.kokoro(part, slow).await || self.dispatcher(part, slow).await)
            {
                continue;
            }
            if !(shown || channels == Channels::Auto && self.display(part).await) {
                return false;
            }
            let ms = part.chars().count() as u64 * if slow { 140 } else { 85 };
            sleep(Duration::from_millis(ms.max(1500))).await;
        }
        true
    }
}

pub(super) struct Live<'a> {
    pub d: &'a Daemon,
    pub status: Option<Connection>,
}

impl Output for Live<'_> {
    async fn display(&mut self, line: &str) -> bool {
        if !self.d.ports.desktop_output {
            return false;
        }
        let show = async {
            if self.status.is_none() {
                self.status = Connection::session().await.ok();
            }
            let bus = self.status.as_ref()?;
            let reply = bus
                .call_method(
                    Some("org.gnome.Shell"),
                    "/dev/heka/Ghost/Desktop",
                    Some("dev.heka.Ghost.Desktop"),
                    "ShowStatus",
                    &(line,),
                )
                .await
                .ok()?;
            reply.body().deserialize::<bool>().ok()
        };
        matches!(
            timeout(Duration::from_millis(400), show).await,
            Ok(Some(true))
        )
    }

    async fn kokoro(&mut self, line: &str, slow: bool) -> bool {
        let Some(models) = self.d.models().filter(|_| self.d.speaks()) else {
            return false;
        };
        let voice = self.d.voice();
        let speed = voice.tts_speed as f32 * if slow { 0.75 } else { 1.0 };
        let voice_id = voice.tts_voice.clone();
        let text = line.to_owned();
        let rendered = tokio::task::spawn_blocking(move || {
            lock(&models.tts).synthesize(&text, &voice_id, speed)
        })
        .await;
        let Ok(Ok(samples)) = rendered else {
            return false;
        };
        !samples.is_empty()
            && (self.d.ports.play)(
                samples,
                ghost_voice::pipeline::TTS_SAMPLE_RATE,
                voice.output_device.clone(),
            )
            .await
            .is_ok()
    }

    async fn dispatcher(&mut self, line: &str, slow: bool) -> bool {
        if !self.d.ports.desktop_output {
            return false;
        }
        let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
            return false;
        };
        let path = PathBuf::from(runtime).join("speech-dispatcher/speechd.sock");
        let say = async {
            let socket = UnixStream::connect(path).await?;
            Dispatcher(BufReader::new(socket)).speak(line, slow).await
        };
        matches!(timeout(Duration::from_secs(45), say).await, Ok(Ok(())))
    }
}

struct Dispatcher(BufReader<UnixStream>);

impl Drop for Dispatcher {
    fn drop(&mut self) {
        // The owner may drop playback at any await. Use only this connection.
        let _ = self.0.get_ref().try_write(b"CANCEL SELF\r\n");
    }
}

impl Dispatcher {
    async fn reply(&mut self) -> io::Result<u16> {
        loop {
            let mut part = String::new();
            (&mut self.0).take(1024).read_line(&mut part).await?;
            if !part.ends_with("\r\n") {
                return Err(io::ErrorKind::InvalidData.into());
            }
            match part.as_bytes().get(3) {
                Some(b'-') => continue,
                Some(b' ') => {
                    return part[..3]
                        .parse()
                        .map_err(|_| io::ErrorKind::InvalidData.into());
                }
                _ => return Err(io::ErrorKind::InvalidData.into()),
            }
        }
    }

    async fn command(&mut self, command: &str) -> io::Result<u16> {
        self.0.get_mut().write_all(command.as_bytes()).await?;
        self.0.get_mut().write_all(b"\r\n").await?;
        let code = self.reply().await?;
        if !(200..300).contains(&code) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(code)
    }

    async fn speak(&mut self, line: &str, slow: bool) -> io::Result<()> {
        for command in [
            "SET SELF CLIENT_NAME local:ghost:reader",
            "SET SELF PRIORITY TEXT",
            "SET SELF SSML_MODE OFF",
            "SET SELF NOTIFICATION END ON",
            "SET SELF NOTIFICATION CANCEL ON",
        ] {
            self.command(command).await?;
        }
        if slow {
            self.command("SET SELF RATE -25").await?;
        }
        if self.command("SPEAK").await? != 230 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut body = String::new();
        for part in line.replace("\r\n", "\n").split(['\n', '\r']) {
            if part.starts_with('.') {
                body.push('.');
            }
            body.push_str(part);
            body.push_str("\r\n");
        }
        body.push('.');
        self.command(&body).await?;
        // A queued message isn't completed playback. 703 is cancellation.
        if self.reply().await? != 702 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_end_acknowledges_speech_and_control_lines_remain_text() {
        for event in [702, 703] {
            let (socket, peer) = UnixStream::pair().unwrap();
            let mut peer = BufReader::new(peer);
            let mut client = Dispatcher(BufReader::new(socket));
            let server = async {
                let mut line = String::new();
                loop {
                    line.clear();
                    assert_ne!(peer.read_line(&mut line).await.unwrap(), 0);
                    if line == "SPEAK\r\n" {
                        peer.get_mut().write_all(b"230 OK\r\n").await.unwrap();
                        break;
                    }
                    peer.get_mut().write_all(b"200 OK\r\n").await.unwrap();
                }
                for expected in ["..", "CANCEL ALL", "...", "."] {
                    line.clear();
                    peer.read_line(&mut line).await.unwrap();
                    assert_eq!(line, format!("{expected}\r\n"));
                }
                peer.get_mut()
                    .write_all(
                        format!("225-1\r\n225 QUEUED\r\n{event}-1\r\n{event} event\r\n").as_bytes(),
                    )
                    .await
                    .unwrap();
            };
            let (result, ()) = tokio::join!(client.speak(".\r\nCANCEL ALL\n..", true), server);
            assert_eq!(result.is_ok(), event == 702);
            drop(client);
            let mut cancel = String::new();
            peer.read_line(&mut cancel).await.unwrap();
            assert_eq!(cancel, "CANCEL SELF\r\n");
        }
    }
}
