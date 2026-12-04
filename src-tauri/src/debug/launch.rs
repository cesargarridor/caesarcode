//! Traduce un comando de Run (`python main.py`, `npm run dev`, `mvn spring-boot:run`...) a la
//! petición DAP `launch`/`attach` que entiende cada adaptador.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{json, Map, Value};

/// Parte una línea de comando respetando comillas simples/dobles. La barra invertida NO escapa
/// (rutas de Windows).
pub fn split_command(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has = false;
    for c in s.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                has = true;
            }
            None if c.is_whitespace() => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            None => cur.push(c),
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Nombre del ejecutable sin ruta ni extensión, en minúsculas (`C:\x\Python.EXE` → `python`).
fn stem(tok: &str) -> String {
    let base = tok.rsplit(['/', '\\']).next().unwrap_or(tok).to_lowercase();
    for ext in [".exe", ".cmd", ".bat", ".ps1"] {
        if let Some(b) = base.strip_suffix(ext) {
            return b.to_string();
        }
    }
    base
}

fn is_python(tok: &str) -> bool {
    let s = stem(tok);
    s == "py" || s == "python" || s.strip_prefix("python").is_some_and(|r| r.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

fn has_sep(tok: &str) -> bool {
    tok.contains('/') || tok.contains('\\')
}

#[derive(Debug, PartialEq, Default)]
pub struct PyLaunch {
    pub program: Option<String>,
    pub module: Option<String>,
    pub args: Vec<String>,
    /// Intérprete explícito de la línea (`.venv\Scripts\python.exe`).
    pub python: Option<String>,
}

pub fn parse_python(tokens: &[String]) -> Result<PyLaunch, String> {
    let mut i = 0;
    let mut out = PyLaunch::default();
    // Envoltorios: `uv run python x.py`, `poetry run python x.py`...
    if let Some(t) = tokens.first() {
        if matches!(stem(t).as_str(), "uv" | "poetry" | "pipenv" | "pdm" | "hatch" | "rye") {
            i = 1;
            if tokens.get(i).is_some_and(|t| t == "run") {
                i += 1;
            }
        }
    }
    match tokens.get(i) {
        Some(t) if is_python(t) => {
            if has_sep(t) {
                out.python = Some(t.clone());
            }
            i += 1;
            while let Some(t) = tokens.get(i) {
                if !t.starts_with('-') {
                    break;
                }
                match t.as_str() {
                    "-m" => {
                        out.module = Some(tokens.get(i + 1).cloned().ok_or("falta el módulo tras -m")?);
                        out.args = tokens[i + 2..].to_vec();
                        return Ok(out);
                    }
                    "-X" | "-W" => i += 2,
                    _ => i += 1,
                }
            }
            let program = tokens.get(i).cloned().ok_or("no hay script que depurar")?;
            out.program = Some(program);
            out.args = tokens[i + 1..].to_vec();
        }
        Some(t) if t.ends_with(".py") => {
            out.program = Some(t.clone());
            out.args = tokens[i + 1..].to_vec();
        }
        // `uvicorn main:app`, `flask run`, `pytest -x`: módulos instalados.
        Some(t) => {
            out.module = Some(t.clone());
            out.args = tokens[i + 1..].to_vec();
        }
        None => return Err("comando vacío".into()),
    }
    Ok(out)
}

#[derive(Debug, PartialEq, Default)]
pub struct NodeLaunch {
    pub program: Option<String>,
    pub runtime_executable: Option<String>,
    pub runtime_args: Vec<String>,
    pub args: Vec<String>,
}

pub fn parse_node(tokens: &[String]) -> Result<NodeLaunch, String> {
    let first = tokens.first().ok_or("comando vacío")?;
    let mut out = NodeLaunch::default();
    if stem(first) == "node" {
        let mut i = 1;
        while let Some(t) = tokens.get(i) {
            if !t.starts_with('-') {
                break;
            }
            out.runtime_args.push(t.clone());
            let takes_value = matches!(t.as_str(), "-r" | "--require" | "--loader" | "--import" | "--experimental-loader" | "--env-file");
            if takes_value {
                if let Some(v) = tokens.get(i + 1) {
                    out.runtime_args.push(v.clone());
                }
                i += 1;
            }
            i += 1;
        }
        out.program = Some(tokens.get(i).cloned().ok_or("no hay script que depurar")?);
        out.args = tokens[i + 1..].to_vec();
    } else {
        // npm / yarn / pnpm / npx / tsx / ts-node / nodemon: js-debug auto-adjunta los procesos hijos.
        out.runtime_executable = Some(first.clone());
        out.runtime_args = tokens[1..].to_vec();
    }
    Ok(out)
}

/// Reescribe el comando de una app JVM para que escuche JDWP. Devuelve `(comando, puerto)`.
pub fn java_debug_command(cmd: &str, port: u16) -> Option<(String, u16)> {
    let tokens = split_command(cmd);
    let first = stem(tokens.first()?);
    let agent = format!("-agentlib:jdwp=transport=dt_socket,server=y,suspend=y,address=127.0.0.1:{port}");
    match first.as_str() {
        "mvn" | "mvnw" if cmd.contains("spring-boot:run") => {
            Some((format!("{cmd} -Dspring-boot.run.jvmArguments=\"{agent}\""), port))
        }
        // `--debug-jvm` de Gradle fija el puerto 5005 y suspende hasta que el depurador se conecta.
        "gradle" | "gradlew" if cmd.contains("bootRun") || cmd.contains("run") => Some((format!("{cmd} --debug-jvm"), 5005)),
        "java" => {
            // El ejecutable puede ir entre comillas (JDK con espacios en la ruta): se conserva tal cual.
            let t = cmd.trim_start();
            let end = match t.chars().next() {
                Some(q @ ('"' | '\'')) => t[1..].find(q).map(|i| i + 2).unwrap_or(t.len()),
                _ => t.find(char::is_whitespace).unwrap_or(t.len()),
            };
            Some((format!("{} {agent} {}", &t[..end], t[end..].trim_start()), port))
        }
        _ => None,
    }
}

pub struct LaunchOpts<'a> {
    pub name: &'a str,
    pub cwd: &'a Path,
    pub env: &'a HashMap<String, String>,
    pub stop_on_entry: bool,
    pub just_my_code: bool,
}

pub struct LaunchPlan {
    pub adapter_id: &'static str,
    /// `launch` | `attach`
    pub request: &'static str,
    pub arguments: Value,
    /// Java: línea que hay que arrancar como servicio ANTES de adjuntar.
    pub pre_run: Option<String>,
    pub attach_port: Option<u16>,
}

fn env_value(env: &HashMap<String, String>, extra: &[(&str, &str)]) -> Value {
    let mut m = Map::new();
    for (k, v) in extra {
        m.insert((*k).into(), json!(v));
    }
    for (k, v) in env {
        m.insert(k.clone(), json!(v));
    }
    Value::Object(m)
}

pub fn plan_python(command: &str, o: &LaunchOpts) -> Result<LaunchPlan, String> {
    let p = parse_python(&split_command(command))?;
    let mut a = json!({
        "type": "python", "request": "launch", "name": o.name,
        "args": p.args, "cwd": o.cwd.to_string_lossy(),
        "env": env_value(o.env, &[("PYTHONUNBUFFERED", "1")]),
        "console": "internalConsole", "justMyCode": o.just_my_code,
        "stopOnEntry": o.stop_on_entry, "showReturnValue": true,
    });
    if let Some(prog) = &p.program {
        a["program"] = json!(o.cwd.join(prog).to_string_lossy());
    }
    if let Some(m) = &p.module {
        a["module"] = json!(m);
    }
    if let Some(py) = &p.python {
        a["python"] = json!(o.cwd.join(py).to_string_lossy());
    }
    Ok(LaunchPlan { adapter_id: "python", request: "launch", arguments: a, pre_run: None, attach_port: None })
}

pub fn plan_node(command: &str, o: &LaunchOpts) -> Result<LaunchPlan, String> {
    let n = parse_node(&split_command(command))?;
    let mut a = json!({
        "type": "pwa-node", "request": "launch", "name": o.name,
        "args": n.args, "runtimeArgs": n.runtime_args, "cwd": o.cwd.to_string_lossy(),
        "env": env_value(o.env, &[]),
        "console": "internalConsole", "stopOnEntry": o.stop_on_entry,
        "skipFiles": if o.just_my_code { json!(["<node_internals>/**"]) } else { json!([]) },
        "sourceMaps": true,
    });
    if let Some(p) = &n.program {
        a["program"] = json!(o.cwd.join(p).to_string_lossy());
    }
    if let Some(r) = &n.runtime_executable {
        a["runtimeExecutable"] = json!(r);
    }
    Ok(LaunchPlan { adapter_id: "node", request: "launch", arguments: a, pre_run: None, attach_port: None })
}

pub fn plan_java(command: &str, o: &LaunchOpts, free_port: u16) -> Result<LaunchPlan, String> {
    let (cmd, port) = java_debug_command(command, free_port)
        .ok_or("no sé cómo abrir JDWP con este comando; usa mvn spring-boot:run, gradle bootRun o java ...")?;
    let a = json!({ "type": "java", "request": "attach", "name": o.name, "hostName": "127.0.0.1", "port": port });
    Ok(LaunchPlan { adapter_id: "java", request: "attach", arguments: a, pre_run: Some(cmd), attach_port: Some(port) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Vec<String> {
        split_command(s)
    }

    #[test]
    fn splits_quotes_and_keeps_backslashes() {
        assert_eq!(t(r#"python "my app.py" --name 'a b' C:\x\y"#), ["python", "my app.py", "--name", "a b", r"C:\x\y"]);
        assert_eq!(t("a  \"\"  b"), ["a", "", "b"]);
        assert!(t("   ").is_empty());
    }

    #[test]
    fn python_variants() {
        let p = parse_python(&t("python -u main.py --port 8000")).unwrap();
        assert_eq!((p.program.as_deref(), p.args.as_slice()), (Some("main.py"), &["--port".to_string(), "8000".to_string()][..]));
        let p = parse_python(&t(r"..\.venv\Scripts\python.exe -m pytest -x")).unwrap();
        assert_eq!(p.module.as_deref(), Some("pytest"));
        assert_eq!(p.python.as_deref(), Some(r"..\.venv\Scripts\python.exe"));
        assert_eq!(p.args, ["-x"]);
        let p = parse_python(&t("uv run python app.py")).unwrap();
        assert_eq!(p.program.as_deref(), Some("app.py"));
        let p = parse_python(&t("uvicorn main:app --reload")).unwrap();
        assert_eq!((p.module.as_deref(), p.program), (Some("uvicorn"), None));
        let p = parse_python(&t("python3.12 -X dev script.py")).unwrap();
        assert_eq!(p.program.as_deref(), Some("script.py"));
        assert!(parse_python(&t("python -m")).is_err());
        assert!(parse_python(&t("python")).is_err());
    }

    #[test]
    fn node_variants() {
        let n = parse_node(&t("node --require ts-node/register src/index.js a b")).unwrap();
        assert_eq!(n.program.as_deref(), Some("src/index.js"));
        assert_eq!(n.runtime_args, ["--require", "ts-node/register"]);
        assert_eq!(n.args, ["a", "b"]);
        let n = parse_node(&t("npm run dev")).unwrap();
        assert_eq!((n.runtime_executable.as_deref(), n.runtime_args.as_slice()), (Some("npm"), &["run".to_string(), "dev".to_string()][..]));
        assert!(n.program.is_none());
    }

    #[test]
    fn java_commands_get_jdwp() {
        let (c, p) = java_debug_command("mvn spring-boot:run", 6006).unwrap();
        assert_eq!(p, 6006);
        assert!(c.contains("-Dspring-boot.run.jvmArguments=\"-agentlib:jdwp=transport=dt_socket,server=y,suspend=y,address=127.0.0.1:6006\""));
        let (c, p) = java_debug_command("./gradlew bootRun", 6006).unwrap();
        assert_eq!((c.as_str(), p), ("./gradlew bootRun --debug-jvm", 5005));
        let (c, _) = java_debug_command("java -jar app.jar", 7000).unwrap();
        assert!(c.starts_with("java -agentlib:jdwp=") && c.ends_with("-jar app.jar"));
        assert!(java_debug_command("npm start", 7000).is_none());
    }

    #[test]
    fn plans_build_dap_arguments() {
        let env: HashMap<String, String> = [("A".to_string(), "1".to_string())].into();
        let cwd = Path::new("/w/app");
        let o = LaunchOpts { name: "main", cwd, env: &env, stop_on_entry: true, just_my_code: false };
        let p = plan_python("python main.py x", &o).unwrap();
        assert_eq!((p.adapter_id, p.request), ("python", "launch"));
        assert_eq!(p.arguments["justMyCode"], false);
        assert_eq!(p.arguments["stopOnEntry"], true);
        assert_eq!(p.arguments["env"]["A"], "1");
        assert_eq!(p.arguments["env"]["PYTHONUNBUFFERED"], "1");
        assert_eq!(p.arguments["args"][0], "x");
        assert!(p.arguments["program"].as_str().unwrap().replace('\\', "/").ends_with("/w/app/main.py"));
        let p = plan_node("npm run dev", &o).unwrap();
        assert_eq!(p.arguments["runtimeExecutable"], "npm");
        assert_eq!(p.arguments["type"], "pwa-node");
        let p = plan_java("mvn spring-boot:run", &o, 6006).unwrap();
        assert_eq!((p.request, p.attach_port), ("attach", Some(6006)));
        assert!(p.pre_run.unwrap().contains("jdwp"));
        assert!(plan_java("make", &o, 6006).is_err());
    }
}
