//! Native greetd IPC client over `$GREETD_SOCK`.
//!
//! Wire format (per greetd-ipc(7)):
//!   - 4-byte native-endian unsigned integer (`u32`) length
//!   - UTF-8 JSON payload (`Request` / `Response`)

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Cap incoming frames so a corrupt socket can never allocate unbounded memory.
const MAX_FRAME_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    CreateSession {
        username: String,
    },
    PostAuthMessageResponse {
        #[serde(skip_serializing_if = "Option::is_none")]
        response: Option<String>,
    },
    StartSession {
        cmd: Vec<String>,
        #[serde(default)]
        env: Vec<String>,
    },
    CancelSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMessageType {
    Visible,
    Secret,
    Info,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorType {
    AuthError,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Success,
    Error {
        error_type: ErrorType,
        description: String,
    },
    AuthMessage {
        auth_message_type: AuthMessageType,
        auth_message: String,
    },
}

pub struct GreetdClient {
    stream: UnixStream,
}

impl GreetdClient {
    pub fn connect(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let stream = UnixStream::connect(path)
            .with_context(|| format!("connecting to greetd socket {}", path.display()))?;
        Ok(Self { stream })
    }

    pub fn connect_env() -> Result<Self> {
        let sock = std::env::var("GREETD_SOCK")
            .context("GREETD_SOCK is not set (run under greetd, or use --preview)")?;
        Self::connect(sock)
    }

    #[cfg(test)]
    pub fn from_stream(stream: UnixStream) -> Self {
        Self { stream }
    }

    pub fn send(&mut self, request: &Request) -> Result<Response> {
        write_frame(&mut self.stream, request)?;
        read_frame(&mut self.stream)
    }

    /// Run a complete single-password login attempt (creating a session, answering PAM
    /// prompts, and starting the chosen session command).
    ///
    /// If PAM requests an interactive follow-up beyond the provided password (for example,
    /// an OTP prompt after the password was already consumed), returns `LoginOutcome::Prompt`.
    pub fn login_with_password(
        &mut self,
        username: &str,
        password: &str,
        cmd: &[String],
        env: &[String],
    ) -> Result<LoginOutcome> {
        let mut resp = self.send(&Request::CreateSession { username: username.to_owned() })?;
        let mut password_sent = false;
        let mut last_info: Option<String> = None;

        for _ in 0..16 {
            match resp {
                Response::Success => {
                    return self.finish_session(cmd, env);
                }
                Response::Error { error_type, description } => {
                    let _ = self.send(&Request::CancelSession);
                    return Ok(LoginOutcome::Failed {
                        auth_error: error_type == ErrorType::AuthError,
                        message: friendly_error(error_type, &description),
                    });
                }
                Response::AuthMessage { auth_message_type, auth_message } => {
                    match auth_message_type {
                        AuthMessageType::Secret if !password_sent => {
                            password_sent = true;
                            resp = self.send(&Request::PostAuthMessageResponse {
                                response: Some(password.to_owned()),
                            })?;
                        }
                        AuthMessageType::Info => {
                            if !auth_message.trim().is_empty() {
                                last_info = Some(auth_message.trim().to_owned());
                            }
                            resp = self.send(&Request::PostAuthMessageResponse { response: None })?;
                        }
                        AuthMessageType::Error => {
                            let msg = auth_message.trim().to_owned();
                            resp = self.send(&Request::PostAuthMessageResponse { response: None })?;
                            if !msg.is_empty() {
                                last_info = Some(msg);
                            }
                        }
                        AuthMessageType::Secret | AuthMessageType::Visible => {
                            return Ok(LoginOutcome::Challenge {
                                secret: auth_message_type == AuthMessageType::Secret,
                                prompt: auth_message,
                                info: last_info,
                            });
                        }
                    }
                }
            }
        }

        let _ = self.send(&Request::CancelSession);
        Ok(LoginOutcome::Failed {
            auth_error: false,
            message: "Authentication exceeded maximum PAM steps".into(),
        })
    }

    /// Continue an active PAM challenge (e.g. 2FA / OTP) with the user's answer.
    pub fn answer_challenge(
        &mut self,
        answer: &str,
        cmd: &[String],
        env: &[String],
    ) -> Result<LoginOutcome> {
        let mut resp = self.send(&Request::PostAuthMessageResponse {
            response: Some(answer.to_owned()),
        })?;
        let mut last_info: Option<String> = None;

        for _ in 0..16 {
            match resp {
                Response::Success => return self.finish_session(cmd, env),
                Response::Error { error_type, description } => {
                    let _ = self.send(&Request::CancelSession);
                    return Ok(LoginOutcome::Failed {
                        auth_error: error_type == ErrorType::AuthError,
                        message: friendly_error(error_type, &description),
                    });
                }
                Response::AuthMessage { auth_message_type, auth_message } => {
                    match auth_message_type {
                        AuthMessageType::Info | AuthMessageType::Error => {
                            if !auth_message.trim().is_empty() {
                                last_info = Some(auth_message.trim().to_owned());
                            }
                            resp = self.send(&Request::PostAuthMessageResponse { response: None })?;
                        }
                        AuthMessageType::Secret | AuthMessageType::Visible => {
                            return Ok(LoginOutcome::Challenge {
                                secret: auth_message_type == AuthMessageType::Secret,
                                prompt: auth_message,
                                info: last_info,
                            });
                        }
                    }
                }
            }
        }

        let _ = self.send(&Request::CancelSession);
        Ok(LoginOutcome::Failed {
            auth_error: false,
            message: "Authentication exceeded maximum PAM steps".into(),
        })
    }

    pub fn cancel(&mut self) {
        let _ = self.send(&Request::CancelSession);
    }

    fn finish_session(&mut self, cmd: &[String], env: &[String]) -> Result<LoginOutcome> {
        match self.send(&Request::StartSession { cmd: cmd.to_vec(), env: env.to_vec() })? {
            Response::Success => Ok(LoginOutcome::Started),
            Response::Error { error_type, description } => {
                let _ = self.send(&Request::CancelSession);
                Ok(LoginOutcome::Failed {
                    auth_error: error_type == ErrorType::AuthError,
                    message: friendly_error(error_type, &description),
                })
            }
            Response::AuthMessage { auth_message, .. } => {
                let _ = self.send(&Request::CancelSession);
                Ok(LoginOutcome::Failed { auth_error: false, message: auth_message })
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginOutcome {
    Started,
    Challenge { secret: bool, prompt: String, info: Option<String> },
    Failed { auth_error: bool, message: String },
}

fn friendly_error(kind: ErrorType, description: &str) -> String {
    let d = description.trim();
    if kind == ErrorType::AuthError {
        if d.is_empty() || d.eq_ignore_ascii_case("PAM_AUTH_ERR") || d.eq_ignore_ascii_case("Authentication failure") {
            return "Incorrect password".into();
        }
    }
    if d.is_empty() { "Authentication failed".into() } else { d.to_owned() }
}

pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec(value).context("serializing greetd IPC message")?;
    let len = u32::try_from(bytes.len()).context("greetd IPC payload too large")?;
    writer.write_all(&len.to_ne_bytes()).context("writing greetd frame length")?;
    writer.write_all(&bytes).context("writing greetd frame body")?;
    writer.flush().context("flushing greetd socket")?;
    Ok(())
}

pub fn read_frame<R: Read, T: for<'de> Deserialize<'de>>(reader: &mut R) -> Result<T> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).context("reading greetd frame length")?;
    let len = u32::from_ne_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        bail!("invalid greetd IPC frame length: {len}");
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).context("reading greetd frame body")?;
    serde_json::from_slice(&buf).context("decoding greetd IPC JSON")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn happy_path_password_and_start_session() {
        let (client_sock, mut server_sock) = UnixStream::pair().unwrap();
        let server = thread::spawn(move || {
            let r1: Request = read_frame(&mut server_sock).unwrap();
            assert_eq!(r1, Request::CreateSession { username: "alice".into() });
            write_frame(
                &mut server_sock,
                &Response::AuthMessage {
                    auth_message_type: AuthMessageType::Secret,
                    auth_message: "Password: ".into(),
                },
            )
            .unwrap();

            let r2: Request = read_frame(&mut server_sock).unwrap();
            assert_eq!(r2, Request::PostAuthMessageResponse { response: Some("s3cr3t".into()) });
            write_frame(&mut server_sock, &Response::Success).unwrap();

            let r3: Request = read_frame(&mut server_sock).unwrap();
            assert_eq!(
                r3,
                Request::StartSession {
                    cmd: vec!["/usr/bin/start-hyprland".into()],
                    env: vec!["XDG_SESSION_TYPE=wayland".into()],
                }
            );
            write_frame(&mut server_sock, &Response::Success).unwrap();
        });

        let mut client = GreetdClient::from_stream(client_sock);
        let outcome = client
            .login_with_password(
                "alice",
                "s3cr3t",
                &["/usr/bin/start-hyprland".into()],
                &["XDG_SESSION_TYPE=wayland".into()],
            )
            .unwrap();
        assert_eq!(outcome, LoginOutcome::Started);
        server.join().unwrap();
    }

    #[test]
    fn wrong_password_cancels_and_reports_friendly_error() {
        let (client_sock, mut server_sock) = UnixStream::pair().unwrap();
        let server = thread::spawn(move || {
            let _: Request = read_frame(&mut server_sock).unwrap();
            write_frame(
                &mut server_sock,
                &Response::AuthMessage {
                    auth_message_type: AuthMessageType::Secret,
                    auth_message: "Password:".into(),
                },
            )
            .unwrap();
            let _: Request = read_frame(&mut server_sock).unwrap();
            write_frame(
                &mut server_sock,
                &Response::Error { error_type: ErrorType::AuthError, description: "PAM_AUTH_ERR".into() },
            )
            .unwrap();
            let cancel: Request = read_frame(&mut server_sock).unwrap();
            assert_eq!(cancel, Request::CancelSession);
            write_frame(&mut server_sock, &Response::Success).unwrap();
        });

        let mut client = GreetdClient::from_stream(client_sock);
        let outcome = client.login_with_password("alice", "bad", &["Hyprland".into()], &[]).unwrap();
        assert_eq!(
            outcome,
            LoginOutcome::Failed { auth_error: true, message: "Incorrect password".into() }
        );
        server.join().unwrap();
    }

    #[test]
    fn multistep_pam_challenge_works() {
        let (client_sock, mut server_sock) = UnixStream::pair().unwrap();
        let server = thread::spawn(move || {
            let _: Request = read_frame(&mut server_sock).unwrap();
            write_frame(
                &mut server_sock,
                &Response::AuthMessage { auth_message_type: AuthMessageType::Secret, auth_message: "Password:".into() },
            )
            .unwrap();
            let _: Request = read_frame(&mut server_sock).unwrap();
            write_frame(
                &mut server_sock,
                &Response::AuthMessage { auth_message_type: AuthMessageType::Visible, auth_message: "OTP code:".into() },
            )
            .unwrap();
            let otp: Request = read_frame(&mut server_sock).unwrap();
            assert_eq!(otp, Request::PostAuthMessageResponse { response: Some("123456".into()) });
            write_frame(&mut server_sock, &Response::Success).unwrap();
            let _: Request = read_frame(&mut server_sock).unwrap();
            write_frame(&mut server_sock, &Response::Success).unwrap();
        });

        let mut client = GreetdClient::from_stream(client_sock);
        let step1 = client.login_with_password("alice", "pw", &["Hyprland".into()], &[]).unwrap();
        assert_eq!(
            step1,
            LoginOutcome::Challenge { secret: false, prompt: "OTP code:".into(), info: None }
        );
        let step2 = client.answer_challenge("123456", &["Hyprland".into()], &[]).unwrap();
        assert_eq!(step2, LoginOutcome::Started);
        server.join().unwrap();
    }
}
