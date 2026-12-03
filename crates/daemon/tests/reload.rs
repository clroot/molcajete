use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use molcajete_protocol::{Instruction, InstructionBuilder, Parser, ProtocolVersion};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_log_reader(child: &mut Child) -> mpsc::Receiver<serde_json::Value> {
    let stdout = child.stdout.take().expect("piped stdout");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            let Ok(line) = line else { break };
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&line) {
                let _ = tx.send(json);
            }
        }
    });
    rx
}

fn wait_for_log(
    rx: &mpsc::Receiver<serde_json::Value>,
    timeout: Duration,
    mut pred: impl FnMut(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for log event");
        let entry = rx
            .recv_timeout(remaining)
            .expect("log channel closed before expected event");
        if pred(&entry) {
            return entry;
        }
    }
}

#[test]
fn precedence_flag_over_env_over_file_over_default() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("molcajeted.toml");
    std::fs::write(
        &cfg_path,
        r#"
        bind_host = "127.0.0.1"
        bind_port = 0
        log_format = "json"
        video = ["h265"]
        image_zstd = false
        encode_threads = 3
        resume_timeout = 55
        resume_timeout_ssh = 77
        resume_max_detached = 5
        "#,
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_molcajeted"))
        .arg("--config")
        .arg(&cfg_path)
        .arg("--resume-timeout")
        .arg("88")
        .env("MOLCAJETED_VIDEO", "h264")
        .env("MOLCAJETED_RESUME_TIMEOUT", "66")
        .env("MOLCAJETED_IMAGE_ZSTD", "true")
        .env("RUST_LOG", "info")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();

    let rx = spawn_log_reader(&mut child);
    let _guard = ChildGuard(child);

    let listening = wait_for_log(&rx, Duration::from_secs(10), |entry| {
        entry.get("message").and_then(|v| v.as_str()) == Some("molcajeted listening")
    });

    // CLI flag overrides env and file.
    assert_eq!(listening["resume_timeout"], 88);
    // Env overrides file.
    assert_eq!(listening["image_zstd"], true);
    assert_eq!(listening["video"], "[H264]");
    // File overrides built-in defaults.
    assert_eq!(listening["resume_timeout_ssh"], 77);
    assert_eq!(listening["resume_max_detached"], 5);
    assert_eq!(listening["encode_threads"], 3);
}

#[cfg(unix)]
async fn run_mock_vnc(listener: TcpListener) {
    loop {
        let Ok((mut sock, _)) = listener.accept().await else {
            break;
        };
        tokio::spawn(async move {
            // RFB 3.8 no-auth handshake.
            if sock.write_all(b"RFB 003.008\n").await.is_err() {
                return;
            }
            let mut client_ver = [0u8; 12];
            if sock.read_exact(&mut client_ver).await.is_err() {
                return;
            }
            // Security types: 1 type (None = 1).
            if sock.write_all(&[1, 1]).await.is_err() {
                return;
            }
            let mut sec_choice = [0u8; 1];
            if sock.read_exact(&mut sec_choice).await.is_err() {
                return;
            }
            // SecurityResult: OK (0).
            if sock.write_all(&0u32.to_be_bytes()).await.is_err() {
                return;
            }
            let mut shared = [0u8; 1];
            if sock.read_exact(&mut shared).await.is_err() {
                return;
            }
            // ServerInit: 64x64, 32bpp RGBA, desktop name "mock".
            let mut init = Vec::with_capacity(28);
            init.extend_from_slice(&64u16.to_be_bytes());
            init.extend_from_slice(&64u16.to_be_bytes());
            init.extend_from_slice(&[
                32, 24, 0, 1, // bpp, depth, big-endian, true-color
                0, 255, 0, 255, 0, 255, // r/g/b max
                16, 8, 0, // r/g/b shifts
                0, 0, 0, // padding
            ]);
            init.extend_from_slice(&4u32.to_be_bytes());
            init.extend_from_slice(b"mock");
            if sock.write_all(&init).await.is_err() {
                return;
            }

            let mut msg_buf = [0u8; 512];
            while let Ok(msg_type) = sock.read_u8().await {
                match msg_type {
                    0 => {
                        // SetPixelFormat (19 remaining bytes).
                        if sock.read_exact(&mut msg_buf[..19]).await.is_err() {
                            break;
                        }
                    }
                    2 => {
                        // SetEncodings: 1 pad + u16 count + count*i32.
                        if sock.read_exact(&mut msg_buf[..3]).await.is_err() {
                            break;
                        }
                        let count = u16::from_be_bytes([msg_buf[1], msg_buf[2]]) as usize;
                        let mut encs = vec![0u8; count * 4];
                        if sock.read_exact(&mut encs).await.is_err() {
                            break;
                        }
                    }
                    3 => {
                        // FramebufferUpdateRequest (9 remaining bytes).
                        if sock.read_exact(&mut msg_buf[..9]).await.is_err() {
                            break;
                        }
                        let mut update = Vec::with_capacity(16 + 64 * 64 * 4);
                        update.extend_from_slice(&[0, 0]); // FramebufferUpdate + pad
                        update.extend_from_slice(&1u16.to_be_bytes()); // 1 rect
                        update.extend_from_slice(&0u16.to_be_bytes()); // x
                        update.extend_from_slice(&0u16.to_be_bytes()); // y
                        update.extend_from_slice(&64u16.to_be_bytes()); // w
                        update.extend_from_slice(&64u16.to_be_bytes()); // h
                        update.extend_from_slice(&0i32.to_be_bytes()); // Raw encoding
                        update.resize(update.len() + 64 * 64 * 4, 0x7f);
                        if sock.write_all(&update).await.is_err() {
                            break;
                        }
                    }
                    4 => {
                        // KeyEvent (7 remaining bytes).
                        if sock.read_exact(&mut msg_buf[..7]).await.is_err() {
                            break;
                        }
                    }
                    5 => {
                        // PointerEvent (5 remaining bytes).
                        if sock.read_exact(&mut msg_buf[..5]).await.is_err() {
                            break;
                        }
                    }
                    6 => {
                        // ClientCutText: 3 pad + u32 len + bytes.
                        if sock.read_exact(&mut msg_buf[..7]).await.is_err() {
                            break;
                        }
                        let len =
                            u32::from_be_bytes([msg_buf[3], msg_buf[4], msg_buf[5], msg_buf[6]])
                                as usize;
                        let mut text = vec![0u8; len];
                        if sock.read_exact(&mut text).await.is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        });
    }
}

#[cfg(unix)]
async fn read_instruction(
    stream: &mut TcpStream,
    parser: &mut Parser,
    timeout: Duration,
) -> Instruction {
    let mut buf = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Some(ins) = parser.next_instruction().unwrap() {
            return ins;
        }
        let n = tokio::time::timeout_at(deadline, stream.read(&mut buf))
            .await
            .expect("timed out reading Guacamole instruction")
            .unwrap();
        assert!(n > 0, "daemon closed Guacamole connection unexpectedly");
        parser.feed(&buf[..n]);
    }
}

#[cfg(unix)]
async fn connect_vnc_session(daemon_addr: &str, vnc_port: u16) -> (TcpStream, Parser) {
    let mut stream = TcpStream::connect(daemon_addr).await.unwrap();
    let mut parser = Parser::new();

    stream
        .write_all(
            InstructionBuilder::new("select")
                .str_arg("vnc")
                .finish()
                .as_bytes(),
        )
        .await
        .unwrap();

    let args_ins = read_instruction(&mut stream, &mut parser, Duration::from_secs(5)).await;
    assert_eq!(args_ins.opcode, "args");
    let arg_names = &args_ins.args[1..];

    let vnc_port_str = vnc_port.to_string();
    let mut connect = InstructionBuilder::new("connect").str_arg(ProtocolVersion::LATEST.as_str());
    for name in arg_names {
        let val = match name.as_str() {
            "hostname" => "127.0.0.1",
            "port" => vnc_port_str.as_str(),
            _ => "",
        };
        connect = connect.str_arg(val);
    }

    let handshake = format!(
        "{}{}{}{}{}",
        InstructionBuilder::new("size")
            .arg(64)
            .arg(64)
            .arg(96)
            .finish(),
        InstructionBuilder::new("audio").finish(),
        InstructionBuilder::new("video")
            .str_arg("video/h264")
            .finish(),
        InstructionBuilder::new("image")
            .str_arg("image/png")
            .finish(),
        connect.finish(),
    );
    stream.write_all(handshake.as_bytes()).await.unwrap();

    let ready = read_instruction(&mut stream, &mut parser, Duration::from_secs(5)).await;
    assert_eq!(ready.opcode, "ready");

    // Wait for initial frame sync.
    loop {
        let ins = read_instruction(&mut stream, &mut parser, Duration::from_secs(5)).await;
        if ins.opcode == "sync" {
            let ack = InstructionBuilder::new("sync").str_arg(ins.arg(0)).finish();
            stream.write_all(ack.as_bytes()).await.unwrap();
            break;
        }
    }
    (stream, parser)
}

#[cfg(unix)]
#[tokio::test]
async fn sighup_reloads_settings_and_keeps_attached_session_alive() {
    let vnc_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let vnc_port = vnc_listener.local_addr().unwrap().port();
    let vnc_task = tokio::spawn(run_mock_vnc(vnc_listener));

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("molcajeted.toml");
    std::fs::write(
        &cfg_path,
        r#"
        bind_host = "127.0.0.1"
        bind_port = 0
        log_format = "json"
        video = ["h264"]
        image_zstd = true
        resume_timeout = 120
        "#,
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_molcajeted"))
        .arg("--config")
        .arg(&cfg_path)
        .env("RUST_LOG", "info")
        // Unoptimized debug futures in session handling exceed Tokio's 2 MiB worker stack.
        .env("RUST_MIN_STACK", "8388608")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();

    let pid = child.id();
    let rx = spawn_log_reader(&mut child);
    let _guard = ChildGuard(child);

    let listening = wait_for_log(&rx, Duration::from_secs(10), |entry| {
        entry.get("message").and_then(|v| v.as_str()) == Some("molcajeted listening")
    });
    let daemon_addr = listening["addr"].as_str().unwrap().to_owned();
    assert_eq!(listening["video"], "[H264]");

    // Establish an active attached VNC session before reload.
    let (mut session1, mut parser1) = connect_vnc_session(&daemon_addr, vnc_port).await;

    // Update hot-reloadable settings AND a restart-only setting (bind_port).
    std::fs::write(
        &cfg_path,
        r#"
        bind_host = "127.0.0.1"
        bind_port = 4999
        log_format = "json"
        video = ["none"]
        image_zstd = false
        resume_timeout = 42
        "#,
    )
    .unwrap();

    let status = Command::new("kill")
        .args(["-HUP", &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success());

    let warn_entry = wait_for_log(&rx, Duration::from_secs(10), |entry| {
        entry.get("message").and_then(|v| v.as_str())
            == Some("some changed settings require a restart to take effect")
    });
    assert!(
        warn_entry["settings"]
            .as_str()
            .unwrap()
            .contains("bind_port")
    );

    let reloaded = wait_for_log(&rx, Duration::from_secs(10), |entry| {
        entry.get("message").and_then(|v| v.as_str()) == Some("reloaded configuration")
    });
    assert_eq!(reloaded["video"], "[]");
    assert_eq!(reloaded["image_zstd"], false);
    assert_eq!(reloaded["resume_timeout"], 42);

    // The attached session remains alive and continues answering input/nop.
    session1
        .write_all(
            InstructionBuilder::new("mouse")
                .arg(10)
                .arg(10)
                .arg(0)
                .finish()
                .as_bytes(),
        )
        .await
        .unwrap();
    // Send a second session after reload and verify it succeeds too.
    let (mut session2, _parser2) = connect_vnc_session(&daemon_addr, vnc_port).await;

    // Invalid TOML on SIGHUP logs an error and keeps running sessions alive.
    std::fs::write(&cfg_path, "not_a_valid_key = true\n").unwrap();
    let status = Command::new("kill")
        .args(["-HUP", &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    wait_for_log(&rx, Duration::from_secs(10), |entry| {
        entry.get("message").and_then(|v| v.as_str())
            == Some("configuration reload failed; keeping current settings")
    });

    // Session 1 can still cleanly send disconnect; daemon did not drop it.
    session1.write_all(b"3.nop;").await.unwrap();
    session2.write_all(b"3.nop;").await.unwrap();
    // Trigger a brief read check with timeout — no EOF expected.
    let mut probe = [0u8; 64];
    match tokio::time::timeout(Duration::from_millis(150), session1.read(&mut probe)).await {
        Ok(Ok(0)) => panic!("session1 was closed across SIGHUP reload"),
        Ok(Ok(n)) => {
            parser1.feed(&probe[..n]);
        }
        Ok(Err(err)) => panic!("session1 read error: {err}"),
        Err(_) => {} // still open and idle
    }

    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
    vnc_task.abort();
}
