//! Pistas accionables para fallos típicos de arranque (AWS / Spring Boot) y resumen enmascarado del entorno.

use std::collections::HashMap;

/// `(clave de deduplicación, pista)` si la línea de log delata una causa conocida.
pub fn hint_for(line: &str) -> Option<(&'static str, &'static str)> {
    let l = line.to_ascii_lowercase();
    let has = |s: &str| l.contains(s);
    if has("unable to load credentials") || has("unable to load aws credentials") || has("no credentials") && has("aws") {
        Some(("aws-creds", "AWS no encuentra credenciales: revisa AWS_PROFILE (selector de perfil AWS), ~/.aws/credentials y ~/.aws/config, o renueva la sesión SSO (`aws sso login --profile <perfil>`)."))
    } else if has("expiredtoken") || has("token has expired") || has("security token included in the request is expired") {
        Some(("aws-expired", "El token de AWS ha caducado: renueva la sesión (`aws sso login --profile <perfil>` o credenciales STS nuevas)."))
    } else if has("unable to find a region") || has("region must be specified") || has("no region provided") {
        Some(("aws-region", "Falta la región de AWS: define AWS_REGION (o region en ~/.aws/config) en el entorno del servicio."))
    } else if has("sdkclientexception") {
        Some(("aws-sdk", "Fallo del SDK de AWS (red/proxy/credenciales): comprueba VPN/proxy corporativo, AWS_PROFILE y AWS_REGION."))
    } else if has("unknownhostexception") || has("unknown host") && has("amazonaws") {
        Some(("dns", "No se resuelve un host (¿VPN apagada o proxy corporativo?): revisa la VPN y HTTP_PROXY/HTTPS_PROXY/NO_PROXY."))
    } else if has("pkix path building failed") || has("unable to find valid certification path") {
        Some(("tls", "Certificado TLS no confiable (proxy corporativo): importa el CA corporativo en el truststore del JDK elegido (keytool -importcert) o define -Djavax.net.ssl.trustStore en las opciones de VM."))
    } else if has("could not resolve placeholder") {
        Some(("placeholder", "Propiedad sin valor: falta una variable de entorno o clave en application-<perfil>.yml. Comprueba el perfil activo (SPRING_PROFILES_ACTIVE) y el .env."))
    } else if has("address already in use") || has("port") && has("already in use") {
        Some(("port", "El puerto ya está ocupado por otro proceso: detén el otro servicio o cambia server.port (el panel Services puede liberar el puerto)."))
    } else if has("beancreationexception") || has("unsatisfieddependencyexception") {
        Some(("bean", "Spring no pudo crear un bean: la causa real suele estar al final de la cadena «Caused by:» más abajo (credenciales, secreto, BD…)."))
    } else if has("resourcenotfoundexception") && has("secretsmanager") || has("secrets manager can't find") {
        Some(("secret", "Secrets Manager no encuentra el secreto: revisa su nombre, la región y el perfil AWS."))
    } else if has("accessdeniedexception") || has("is not authorized to perform") {
        Some(("aws-denied", "AWS denegó el acceso: el perfil/rol activo no tiene permisos para esa acción (¿perfil AWS correcto en el selector?)."))
    } else if has("could not find or load main class") || has("classnotfoundexception") && has("main") {
        Some(("main", "No se encuentra la clase main: recompila el módulo o revisa la clase main de la configuración."))
    } else {
        None
    }
}

/// ¿El nombre de variable parece un secreto?
pub fn is_secret_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["SECRET", "TOKEN", "PASSWORD", "PASSWD", "PASS", "KEY", "CREDENTIAL", "AUTH", "COOKIE"].iter().any(|s| n.contains(s))
}

/// Quita `usuario:clave@` de una URL de proxy.
fn strip_userinfo(v: &str) -> String {
    match (v.find("://"), v.rfind('@')) {
        (Some(i), Some(a)) if a > i => format!("{}***@{}", &v[..i + 3], &v[a + 1..]),
        _ => v.to_string(),
    }
}

const SHOWN: &[&str] = &[
    "AWS_PROFILE", "AWS_REGION", "AWS_DEFAULT_REGION", "SPRING_PROFILES_ACTIVE", "JAVA_HOME", "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY",
    "AWS_CA_BUNDLE", "AWS_SHARED_CREDENTIALS_FILE", "AWS_CONFIG_FILE",
];

/// Líneas `[CaesarCode] env: …` con las variables relevantes (valores) y los NOMBRES del resto de las que
/// añade CaesarCode. Nunca imprime el valor de algo que parezca un secreto.
pub fn env_summary(overrides: &HashMap<String, String>, system: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut shown = Vec::new();
    for k in SHOWN {
        let (v, from) = match overrides.get(*k) {
            Some(v) => (v.clone(), ""),
            None => match system(k) {
                Some(v) => (v, " (sistema)"),
                None => continue,
            },
        };
        let v = if is_secret_name(k) { "***".to_string() } else { strip_userinfo(&v) };
        shown.push(format!("{k}={v}{from}"));
    }
    let mut others: Vec<String> = overrides
        .keys()
        .filter(|k| !SHOWN.contains(&k.as_str()))
        .map(|k| if is_secret_name(k) { format!("{k}=***") } else { k.clone() })
        .collect();
    others.sort();
    let mut out = Vec::new();
    out.push(if shown.is_empty() { "[CaesarCode] env: (sin AWS_PROFILE/AWS_REGION/SPRING_PROFILES_ACTIVE definidos)".to_string() } else { format!("[CaesarCode] env: {}", shown.join("  ")) });
    if !others.is_empty() {
        out.push(format!("[CaesarCode] env (+{} de CaesarCode/.env/config): {}", others.len(), others.join(", ")));
    }
    out
}

/// ¿Existe el perfil AWS en ~/.aws/credentials o ~/.aws/config? `None` si no se pudo comprobar.
pub fn aws_profile_exists(profile: &str, home: &std::path::Path) -> Option<bool> {
    let mut checked = false;
    for (f, header) in [("credentials", format!("[{profile}]")), ("config", format!("[profile {profile}]"))] {
        if let Ok(t) = std::fs::read_to_string(home.join(".aws").join(f)) {
            checked = true;
            let default_ok = profile == "default" && t.contains("[default]");
            if default_ok || t.lines().any(|l| l.trim() == header) {
                return Some(true);
            }
        }
    }
    if checked { Some(false) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_for_typical_failures() {
        assert_eq!(hint_for("Caused by: com.amazonaws.SdkClientException: Unable to load credentials from any of the providers").unwrap().0, "aws-creds");
        assert_eq!(hint_for("java.net.UnknownHostException: secretsmanager.eu-west-1.amazonaws.com").unwrap().0, "dns");
        assert_eq!(hint_for("Caused by: java.net.BindException: Address already in use: bind").unwrap().0, "port");
        assert_eq!(hint_for("Could not resolve placeholder 'db.url' in value \"${db.url}\"").unwrap().0, "placeholder");
        assert_eq!(hint_for("org.springframework.beans.factory.BeanCreationException: Error creating bean").unwrap().0, "bean");
        assert!(hint_for("Started Application in 4.2 seconds").is_none());
    }

    #[test]
    fn summary_masks_secrets_and_proxy_credentials() {
        let mut o = HashMap::new();
        o.insert("AWS_PROFILE".to_string(), "GPSDEV".to_string());
        o.insert("AWS_SECRET_ACCESS_KEY".to_string(), "topsecret".to_string());
        o.insert("DB_PASSWORD".to_string(), "hunter2".to_string());
        o.insert("HTTPS_PROXY".to_string(), "http://user:pw@proxy:8080".to_string());
        o.insert("FOO".to_string(), "bar".to_string());
        let sys = |k: &str| if k == "AWS_REGION" { Some("eu-west-1".to_string()) } else { None };
        let text = env_summary(&o, &sys).join("\n");
        for leak in ["topsecret", "hunter2", "user:pw", "bar"] {
            assert!(!text.contains(leak), "filtra {leak}: {text}");
        }
        assert!(text.contains("AWS_PROFILE=GPSDEV") && text.contains("AWS_REGION=eu-west-1 (sistema)") && text.contains("FOO"));
    }
}
