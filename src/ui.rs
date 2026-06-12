//! Interface web locale de configuration : enregistre/retire le serveur MCP dans
//! les fichiers de config des clients IA (Claude Code, Codex, Gemini, OpenCode).
//!
//! Securite : ce binaire donne un controle total du PC. L'interface n'ecoute que
//! sur 127.0.0.1, mais une page web malveillante ouverte dans le navigateur de
//! l'utilisateur pourrait tenter un CSRF (ou un DNS-rebinding) vers ce port pour
//! auto-enregistrer le serveur. Trois gardes s'appliquent : verification du Host
//! (anti DNS-rebinding, sur toutes les requetes), de l'Origin et d'un jeton
//! anti-CSRF injecte dans la page et exige sur les routes de mutation.

use crate::clients;
use serde_json::{json, Value};
use std::io::Cursor;
use tiny_http::{Header, Method, Request, Response, Server};

const INDEX_HTML: &str = include_str!("ui.html");
const ADDR: &str = "127.0.0.1:7333";

/// Hotes acceptes dans l'en-tete Host (anti DNS-rebinding).
const ALLOWED_HOSTS: &[&str] = &["127.0.0.1:7333", "localhost:7333"];
/// Origines acceptees pour les requetes de mutation.
const ALLOWED_ORIGINS: &[&str] = &["http://127.0.0.1:7333", "http://localhost:7333"];

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let server =
        Server::http(ADDR).map_err(|e| format!("demarrage du serveur HTTP impossible: {e}"))?;
    let token = gen_token();
    let url = format!("http://{ADDR}/");
    eprintln!("[pc-control-mcp] interface de configuration ouverte : {url}");
    open_browser(&url);

    for mut request in server.incoming_requests() {
        let method = request.method().clone();
        let path = request.url().split('?').next().unwrap_or("").to_string();
        let response = route(&token, &method, &path, &mut request);
        let _ = request.respond(response);
    }
    Ok(())
}

fn route(
    token: &str,
    method: &Method,
    path: &str,
    request: &mut Request,
) -> Response<Cursor<Vec<u8>>> {
    // Garde anti DNS-rebinding : applique a TOUTES les requetes.
    if !host_ok(header(request, "Host")) {
        return forbidden("hote non autorise");
    }

    // La garde porteuse est host_ok : le navigateur derive Host de l'URL et
    // interdit a une page de l'ecraser (forbidden header), donc une page tierce
    // ne peut JAMAIS atteindre ce serveur avec un Host de la liste blanche, que
    // ce soit en CSRF direct ou en DNS-rebinding. Origin et le jeton sont une
    // defense en profondeur sur les mutations. Ne jamais affaiblir host_ok.
    match (method, path) {
        (&Method::Get, "/") => html(&INDEX_HTML.replace("__CSRF_TOKEN__", token)),
        (&Method::Get, "/api/status") => json_resp(&status_json()),
        (&Method::Post, "/api/add") | (&Method::Post, "/api/remove") => {
            // Mutation : exige une origine locale ET le jeton anti-CSRF. Si Origin
            // est absent (ex curl), seul le jeton protege -> d'ou un jeton fort.
            if !origin_ok(header(request, "Origin"))
                || !token_ok(header(request, "X-CSRF-Token"), token)
            {
                return forbidden("requete refusee (origine ou jeton invalide)");
            }
            act(&read_body(request), path == "/api/add")
        }
        _ => Response::from_string("Not Found").with_status_code(404),
    }
}

// --- Gardes de securite (fonctions pures, testables) ---

/// Lit un en-tete par nom (insensible a la casse).
fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

/// HTTP/1.1 impose un Host ; on n'accepte que les hotes loopback connus (port
/// inclus, comparaison exacte). Bloque le DNS-rebinding : une page sur un
/// domaine resolvant vers 127.0.0.1 enverrait son propre domaine dans Host.
fn host_ok(host: Option<&str>) -> bool {
    matches!(host, Some(h) if ALLOWED_HOSTS.contains(&h))
}

/// Origin absent (client non navigateur, ex curl) : tolere, le jeton fait foi.
/// Origin present : doit correspondre a l'interface locale (bloque le CSRF
/// cross-site, car un navigateur envoie toujours Origin sur un POST cross-site).
fn origin_ok(origin: Option<&str>) -> bool {
    match origin {
        None => true,
        Some(o) => ALLOWED_ORIGINS.contains(&o),
    }
}

/// Le jeton, injecte dans la page servie, n'est connu que d'un client ayant
/// charge l'interface depuis ce serveur ; une page tierce ne peut pas le lire.
fn token_ok(provided: Option<&str>, expected: &str) -> bool {
    provided == Some(expected)
}

fn forbidden(msg: &str) -> Response<Cursor<Vec<u8>>> {
    Response::from_string(msg).with_status_code(403)
}

/// Jeton anti-CSRF de 128 bits issus du CSPRNG systeme (getrandom : ProcessPrng
/// sous Windows), hex-encode sur 32 caracteres. Genere a chaque lancement ; une
/// page tierce ne peut ni le lire ni le deviner.
fn gen_token() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("CSPRNG systeme indisponible");
    let mut out = String::with_capacity(32);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

// --- Logique applicative (inchangee) ---

fn status_json() -> Value {
    let arr: Vec<Value> = clients::all()
        .iter()
        .map(|c| {
            let s = clients::status(c);
            json!({
                "id": s.id,
                "name": s.name,
                "path": s.path,
                "exists": s.exists,
                "registered": s.registered
            })
        })
        .collect();
    json!({ "exe": clients::exe_path(), "clients": arr })
}

fn act(body: &Value, add: bool) -> Response<Cursor<Vec<u8>>> {
    let ids: Vec<String> = body
        .get("clients")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();

    let exe = clients::exe_path();
    let mut results = Vec::new();
    for id in &ids {
        match clients::find(id) {
            Some(c) => {
                let r = if add { clients::add(&c, &exe) } else { clients::remove(&c) };
                results.push(json!({
                    "id": id,
                    "ok": r.is_ok(),
                    "error": r.as_ref().err().map(|e| e.to_string())
                }));
            }
            None => results.push(json!({ "id": id, "ok": false, "error": "client inconnu" })),
        }
    }

    json_resp(&json!({ "results": results, "status": status_json() }))
}

fn read_body(request: &mut Request) -> Value {
    let mut s = String::new();
    let _ = request.as_reader().read_to_string(&mut s);
    serde_json::from_str(&s).unwrap_or_else(|_| json!({}))
}

fn json_resp(v: &Value) -> Response<Cursor<Vec<u8>>> {
    let header =
        Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]).unwrap();
    Response::from_data(v.to_string().into_bytes()).with_header(header)
}

fn html(body: &str) -> Response<Cursor<Vec<u8>>> {
    let header = Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..]).unwrap();
    Response::from_data(body.as_bytes().to_vec()).with_header(header)
}

fn open_browser(url: &str) {
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_n_accepte_que_le_loopback_connu() {
        assert!(host_ok(Some("127.0.0.1:7333")));
        assert!(host_ok(Some("localhost:7333")));
        assert!(!host_ok(Some("evil.com:7333"))); // DNS-rebinding
        assert!(!host_ok(Some("127.0.0.1:8080"))); // autre port
        assert!(!host_ok(Some("127.0.0.1:7333 "))); // espace parasite
        assert!(!host_ok(None)); // Host absent (HTTP/1.0, requete forgee)
    }

    #[test]
    fn origin_rejette_le_cross_site_mais_tolere_l_absence() {
        assert!(origin_ok(None)); // client non navigateur (curl)
        assert!(origin_ok(Some("http://127.0.0.1:7333")));
        assert!(origin_ok(Some("http://localhost:7333")));
        assert!(!origin_ok(Some("https://evil.com"))); // CSRF cross-site
        assert!(!origin_ok(Some("null"))); // iframe sandbox
    }

    #[test]
    fn token_exige_une_correspondance_exacte() {
        assert!(token_ok(Some("abc123"), "abc123"));
        assert!(!token_ok(Some("abc124"), "abc123"));
        assert!(!token_ok(Some(""), "abc123"));
        assert!(!token_ok(None, "abc123")); // en-tete absent
    }

    #[test]
    fn gen_token_produit_un_hex_de_128_bits_unique() {
        let a = gen_token();
        let b = gen_token();
        assert_eq!(a.len(), 32); // 16 octets -> 32 hex
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b); // deux lancements -> deux jetons
    }
}
