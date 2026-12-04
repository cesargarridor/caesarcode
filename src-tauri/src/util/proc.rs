//! Utilidades de procesos. En Windows evita abrir ventanas de consola.

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `std::process::Command` sin ventana en Windows; no-op en el resto.
#[allow(unused_variables)]
pub fn no_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Versión para `tokio::process::Command`.
#[allow(unused_variables)]
pub fn no_window_tokio(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Resultado de [`run_streaming`].
pub struct Streamed {
    pub code: Option<i32>,
    pub cancelled: bool,
    /// Últimas líneas (stdout+stderr mezclados) para el mensaje de error.
    pub tail: Vec<String>,
}

/// Ejecuta `cmd` entregando CADA línea de stdout y stderr a `on_line` en cuanto aparece (nada de `output()`,
/// que callaba hasta el final). Si `cancelled()` pasa a true mata el árbol de procesos. Avisa cada 15 s sin salida.
pub fn run_streaming(mut cmd: std::process::Command, on_line: &mut dyn FnMut(&str), cancelled: &dyn Fn() -> bool) -> std::io::Result<Streamed> {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    no_window(&mut cmd);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    let pipes: [Option<Box<dyn std::io::Read + Send>>; 2] = [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    ];
    for p in pipes.into_iter().flatten() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            let mut r = BufReader::new(p);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match r.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                }
            }
        }));
    }
    drop(tx);
    let started = Instant::now();
    let mut last = Instant::now();
    let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut was_cancelled = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(150)) {
            Ok(line) => {
                last = Instant::now();
                on_line(&line);
                tail.push_back(line);
                if tail.len() > 60 {
                    tail.pop_front();
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !was_cancelled && cancelled() {
                    was_cancelled = true;
                    match child.id() {
                        pid if pid > 0 => crate::services::process_tree::kill_tree(pid, Duration::from_millis(500), true),
                        _ => {}
                    }
                    let _ = child.kill();
                } else if last.elapsed() >= Duration::from_secs(15) {
                    last = Instant::now();
                    on_line(&format!("[CaesarCode] … sigue trabajando ({} s sin novedades; si es la primera vez puede estar descargando dependencias)", started.elapsed().as_secs()));
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child.wait()?;
    for r in readers {
        let _ = r.join();
    }
    Ok(Streamed { code: status.code(), cancelled: was_cancelled, tail: tail.into_iter().collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_stdout_and_stderr_lines_and_reports_failure() {
        let mut cmd;
        if cfg!(windows) {
            cmd = std::process::Command::new("cmd");
            cmd.args(["/C", "echo uno & echo dos 1>&2 & exit 3"]);
        } else {
            cmd = std::process::Command::new("sh");
            cmd.args(["-c", "echo uno; echo dos 1>&2; exit 3"]);
        }
        let mut got = Vec::new();
        let r = run_streaming(cmd, &mut |l| got.push(l.to_string()), &|| false).unwrap();
        assert_eq!(r.code, Some(3));
        assert!(got.iter().any(|l| l.trim() == "uno") && got.iter().any(|l| l.trim() == "dos"), "{got:?}");
        assert!(r.tail.iter().any(|l| l.trim() == "dos"));
    }
}
