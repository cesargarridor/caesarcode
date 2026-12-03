//! Ejecución de CFR, caché de resultados y descarga de `cfr.jar`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::error::{AppError, AppResult};
use crate::util::proc::no_window;

pub const CFR_URL: &str = "https://github.com/leibnitz27/cfr/releases/download/0.152/cfr-0.152.jar";
/// SHA-256 fijado de `cfr-0.152.jar`. `None` hasta que se fije el valor oficial (ver informe del paquete A):
/// mientras tanto solo se valida que sea un zip de tamaño razonable.
pub const CFR_SHA256: Option<&str> = None;
const MAX_JAR_BYTES: usize = 20 * 1024 * 1024;
const RUN_TIMEOUT: Duration = Duration::from_secs(60);

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

pub fn cfr_path() -> PathBuf {
    home_dir().unwrap_or_default().join(".caesar").join("tools").join("cfr.jar")
}

pub fn cache_root() -> PathBuf {
    home_dir().unwrap_or_default().join(".caesar").join("cache").join("decompiled")
}

/// `java` de `JAVA_HOME/bin` o del PATH.
pub fn find_java() -> Option<PathBuf> {
    if let Some(jh) = std::env::var_os("JAVA_HOME") {
        let exe = if cfg!(windows) { "java.exe" } else { "java" };
        let p = PathBuf::from(jh).join("bin").join(exe);
        if p.is_file() {
            return Some(p);
        }
    }
    which::which("java").ok()
}

/// Directorio de caché para un jar: `<cache>/<sha256(ruta + mtime)[..16]>`.
pub fn cache_dir_for(jar: &Path) -> PathBuf {
    let mtime = std::fs::metadata(jar)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let key = format!("{}|{}", jar.to_string_lossy(), mtime);
    cache_root().join(&sha256_hex(key.as_bytes())[..16])
}

/// Ruta del `.java` esperado para `fqcn` dentro de `dir`.
pub fn java_file_for(dir: &Path, fqcn: &str) -> PathBuf {
    let mut p = dir.to_path_buf();
    let mut parts: Vec<&str> = fqcn.split('.').collect();
    let last = parts.pop().unwrap_or("");
    for s in parts {
        p.push(s);
    }
    p.push(format!("{last}.java"));
    p
}

/// Un FQCN legítimo solo tiene identificadores Java separados por puntos. Evita salir de la caché
/// (`..`, `/`, `\`) e inyectar opciones en la línea de CFR (`--...`).
pub fn valid_fqcn(fqcn: &str) -> bool {
    !fqcn.is_empty()
        && fqcn.len() <= 300
        && fqcn.split('.').all(|p| {
            let mut ch = p.chars();
            matches!(ch.next(), Some(c) if c.is_alphabetic() || c == '_' || c == '$')
                && ch.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        })
}

/// Decompila `fqcn` del `jar` en la caché. Devuelve `(ruta, desde_caché)`. Bloqueante.
pub fn decompile(jar: &Path, fqcn: &str) -> AppResult<(PathBuf, bool)> {
    if !valid_fqcn(fqcn) {
        return Err(AppError::InvalidArgument(format!("nombre de clase no válido: {fqcn}")));
    }
    let dir = cache_dir_for(jar);
    let out = java_file_for(&dir, fqcn);
    if out.is_file() {
        return Ok((out, true));
    }
    let java = find_java().ok_or_else(|| AppError::Other("No se encontró Java (JAVA_HOME o PATH)".into()))?;
    let cfr = cfr_path();
    if !cfr.is_file() {
        return Err(AppError::Other("CFR no está instalado".into()));
    }
    std::fs::create_dir_all(&dir)?;
    let mut cmd = std::process::Command::new(java);
    cmd.arg("-jar")
        .arg(&cfr)
        .arg("--extraclasspath")
        .arg(jar)
        .arg(fqcn)
        .arg("--outputdir")
        .arg(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    no_window(&mut cmd);
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    loop {
        match child.try_wait()? {
            Some(_) => break,
            None if start.elapsed() > RUN_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AppError::Other("CFR tardó más de 60 s".into()));
            }
            None => std::thread::sleep(Duration::from_millis(40)),
        }
    }
    if out.is_file() {
        Ok((out, false))
    } else {
        Err(AppError::Other(format!("CFR no generó {fqcn}")))
    }
}

/// Descarga `cfr.jar` a un `.part`, verifica y renombra.
pub async fn install() -> AppResult<()> {
    let mut resp = reqwest::Client::new()
        .get(CFR_URL)
        .header("User-Agent", "CaesarCode")
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| AppError::Other(format!("Descarga de CFR: {e}")))?;
    let mut data: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| AppError::Other(format!("Descarga de CFR: {e}")))? {
        data.extend_from_slice(&chunk);
        if data.len() > MAX_JAR_BYTES {
            return Err(AppError::Other("CFR: archivo demasiado grande".into()));
        }
    }
    verify_jar(&data)?;
    crate::util::run_blocking(move || {
        let dest = cfr_path();
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let part = dest.with_extension("jar.part");
        std::fs::write(&part, &data)?;
        std::fs::rename(&part, &dest).inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })?;
        Ok(())
    })
    .await
}

fn verify_jar(data: &[u8]) -> AppResult<()> {
    if data.len() < 100_000 || !data.starts_with(b"PK") {
        return Err(AppError::Other("CFR: el archivo descargado no es un jar válido".into()));
    }
    if let Some(expected) = CFR_SHA256 {
        if !sha256_hex(data).eq_ignore_ascii_case(expected) {
            return Err(AppError::Other("CFR: la suma SHA-256 no coincide".into()));
        }
    }
    Ok(())
}

// ---- SHA-256 (sin dependencia nueva) ----

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
    0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
    0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
    0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
    0xc67178f2,
];

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] =
        [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn java_file_path_from_fqcn() {
        let p = java_file_for(Path::new("/c/x"), "org.foo.Bar");
        assert_eq!(p, Path::new("/c/x").join("org").join("foo").join("Bar.java"));
        assert_eq!(java_file_for(Path::new("/c"), "Solo"), Path::new("/c").join("Solo.java"));
    }

    #[test]
    fn fqcn_rejects_traversal_and_options() {
        assert!(valid_fqcn("org.foo.Bar$Inner"));
        assert!(!valid_fqcn("..\u{5c}..\u{5c}evil"));
        assert!(!valid_fqcn("a/b.C"));
        assert!(!valid_fqcn("--outputdir"));
        assert!(!valid_fqcn(""));
    }

    #[test]
    fn jar_verification() {
        assert!(verify_jar(b"PK").is_err());
        let mut big = vec![0u8; 200_000];
        big[0] = b'P';
        big[1] = b'K';
        assert!(verify_jar(&big).is_ok());
    }
}
