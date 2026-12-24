//! Assinatura AWS Signature Version 4 (SigV4) das requisições ao serviço `s3` (ADR 0442).
//!
//! Só a montagem do texto assinado: a criptografia é o HMAC-SHA256 e o SHA-256 dos crates
//! `hmac` e `sha2` (RustCrypto). A requisição chega já com o caminho, a consulta e os
//! cabeçalhos que vão para a rede; daqui sai o valor do cabeçalho `Authorization`.

use std::fmt::Write as _;

use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::{Digest as _, Sha256};

/// O algoritmo do cabeçalho `Authorization`.
const ALGORITHM: &str = "AWS4-HMAC-SHA256";

/// O SHA-256 de um corpo vazio, em hexadecimal: o `x-amz-content-sha256` de `GET`, `HEAD` e
/// `DELETE`.
pub(crate) const EMPTY_PAYLOAD_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// As credenciais que assinam: o id da chave de acesso e o segredo.
pub(crate) struct Credentials<'a> {
    pub access_key_id: &'a str,
    pub secret_access_key: &'a str,
}

/// Onde a assinatura vale: a região (`us-east-1`) e o serviço (`s3`).
pub(crate) struct Scope<'a> {
    pub region: &'a str,
    pub service: &'a str,
}

/// A requisição a assinar, como vai para a rede.
pub(crate) struct SignedRequest<'a> {
    /// `GET`, `PUT`, `HEAD`, `DELETE`…
    pub method: &'a str,
    /// O caminho sem a consulta: cada segmento é codificado aqui (`/test$file.text` vira
    /// `/test%24file.text`), então ele chega cru.
    pub path: &'a str,
    /// Os parâmetros da consulta, crus; um sem valor (`?lifecycle`) tem valor vazio.
    pub query: &'a [(&'a str, &'a str)],
    /// Os cabeçalhos assinados (nome e valor); `host` e `x-amz-date` precisam estar aqui.
    pub headers: &'a [(&'a str, &'a str)],
    /// O SHA-256 do corpo em hexadecimal (`x-amz-content-sha256`).
    pub payload_sha256: &'a str,
}

/// O valor do cabeçalho `Authorization` de `request`, assinada em `amz_date` (o mesmo
/// `AAAAMMDDThhmmssZ` do cabeçalho `x-amz-date`).
pub(crate) fn authorization(
    credentials: &Credentials<'_>,
    scope: &Scope<'_>,
    amz_date: &str,
    request: &SignedRequest<'_>,
) -> String {
    let credential_scope = credential_scope(scope, amz_date);
    let (signature, signed_headers) = sign(credentials, scope, amz_date, request);
    format!(
        "{ALGORITHM} Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        credentials.access_key_id
    )
}

/// O corpo de uma URL pré-assinada: não é conhecido na assinatura.
pub(crate) const UNSIGNED_PAYLOAD: &str = "UNSIGNED-PAYLOAD";

/// Uma URL pré-assinada (SigV4 pela consulta, ADR 0449): o caminho e a consulta, com os
/// parâmetros `X-Amz-*`, só o `host` assinado, o corpo `UNSIGNED-PAYLOAD` e a assinatura no
/// fim. `extra` são parâmetros a mais, assinados também (`response-content-disposition`).
pub(crate) fn presign(
    credentials: &Credentials<'_>,
    scope: &Scope<'_>,
    amz_date: &str,
    request: &Presigned<'_>,
) -> String {
    let credential = format!("{}/{}", credentials.access_key_id, credential_scope(scope, amz_date));
    let expires = request.expires_secs.to_string();
    let mut headers: Vec<(&str, &str)> = vec![("host", request.host)];
    headers.extend_from_slice(request.headers);
    let mut names: Vec<String> = headers.iter().map(|(name, _)| name.to_ascii_lowercase()).collect();
    names.sort();
    let signed_headers = names.join(";");
    let mut query: Vec<(&str, &str)> = vec![
        ("X-Amz-Algorithm", ALGORITHM),
        ("X-Amz-Credential", &credential),
        ("X-Amz-Date", amz_date),
        ("X-Amz-Expires", &expires),
        ("X-Amz-SignedHeaders", &signed_headers),
    ];
    query.extend_from_slice(request.extra);
    let signed = SignedRequest {
        method: request.method,
        path: request.path,
        query: &query,
        headers: &headers,
        payload_sha256: UNSIGNED_PAYLOAD,
    };
    let (signature, _) = sign(credentials, scope, amz_date, &signed);
    format!("{}?{}&X-Amz-Signature={signature}", encode_path(request.path), canonical_query(&query))
}

/// O que uma URL pré-assinada autoriza.
pub(crate) struct Presigned<'a> {
    pub method: &'a str,
    /// O valor do `Host` que o navegador vai mandar.
    pub host: &'a str,
    /// O caminho sem a consulta, cru.
    pub path: &'a str,
    /// Por quantos segundos a URL vale, de 1 a 604 800 (7 dias).
    pub expires_secs: u64,
    /// Cabeçalhos assinados além do `host`, que o navegador precisa mandar com esses valores
    /// (`content-length` de um envio, ADR 0453).
    pub headers: &'a [(&'a str, &'a str)],
    pub extra: &'a [(&'a str, &'a str)],
}

/// `AAAAMMDD/<região>/<serviço>/aws4_request`.
fn credential_scope(scope: &Scope<'_>, amz_date: &str) -> String {
    let date = amz_date.get(..8).unwrap_or(amz_date);
    format!("{date}/{}/{}/aws4_request", scope.region, scope.service)
}

/// A assinatura de `request` e a lista dos cabeçalhos assinados.
fn sign(
    credentials: &Credentials<'_>,
    scope: &Scope<'_>,
    amz_date: &str,
    request: &SignedRequest<'_>,
) -> (String, String) {
    let date = amz_date.get(..8).unwrap_or(amz_date);
    let credential_scope = credential_scope(scope, amz_date);
    let (canonical, signed_headers) = canonical_request(request);
    let string_to_sign = format!("{ALGORITHM}\n{amz_date}\n{credential_scope}\n{}", sha256_hex(canonical.as_bytes()));

    let secret = format!("AWS4{}", credentials.secret_access_key);
    let key = hmac(secret.as_bytes(), date.as_bytes());
    let key = hmac(&key, scope.region.as_bytes());
    let key = hmac(&key, scope.service.as_bytes());
    let key = hmac(&key, b"aws4_request");
    (hex(&hmac(&key, string_to_sign.as_bytes())), signed_headers)
}

/// O caminho como vai para a rede: cada segmento codificado como a SigV4 o assina.
pub(crate) fn encode_path(path: &str) -> String {
    encode(path, Slash::Keep)
}

/// A consulta canônica (`partNumber=1&uploadId=abc`): cada nome e valor codificado e os pares
/// em ordem. Serve também de consulta da URL, para a requisição enviada bater com a assinada.
pub(crate) fn canonical_query(query: &[(&str, &str)]) -> String {
    let mut pairs: Vec<(String, String)> =
        query.iter().map(|(k, v)| (encode(k, Slash::Encode), encode(v, Slash::Encode))).collect();
    pairs.sort();
    pairs.into_iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")
}

/// O `x-amz-date` (`AAAAMMDDThhmmssZ`, UTC) de `secs` segundos desde 1970.
pub(crate) fn amz_date(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(i64::MAX);
    let time = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z", time / 3600, time % 3600 / 60, time % 60)
}

/// Ano, mês e dia do dia `days` desde 1970-01-01, pelo algoritmo de Howard Hinnant.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// O SHA-256 de `bytes` em hexadecimal minúsculo.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// A requisição canônica e a lista dos cabeçalhos assinados (`host;x-amz-date`).
fn canonical_request(request: &SignedRequest<'_>) -> (String, String) {
    let path = encode(request.path, Slash::Keep);
    let path = if path.is_empty() { "/".to_owned() } else { path };

    let query = canonical_query(request.query);

    let mut headers: Vec<(String, String)> =
        request.headers.iter().map(|(name, value)| (name.to_ascii_lowercase(), collapse(value))).collect();
    headers.sort();
    let canonical_headers: String = headers.iter().map(|(name, value)| format!("{name}:{value}\n")).collect();
    let signed_headers = headers.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(";");

    let canonical = format!(
        "{}\n{path}\n{query}\n{canonical_headers}\n{signed_headers}\n{}",
        request.method, request.payload_sha256
    );
    (canonical, signed_headers)
}

/// Se a `/` do caminho fica como está (no caminho) ou é codificada (na consulta).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Slash {
    Keep,
    Encode,
}

/// A codificação de URI da SigV4: só `A-Z a-z 0-9 - _ . ~` ficam como estão; o resto vira
/// `%XX` em maiúsculas, byte a byte do UTF-8.
fn encode(text: &str, slash: Slash) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~')
            || (byte == b'/' && slash == Slash::Keep)
        {
            out.push(char::from(byte));
        } else {
            // Escrever numa `String` não falha.
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// O valor do cabeçalho sem os espaços das pontas e com cada sequência de espaços reduzida a um.
fn collapse(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    match Hmac::<Sha256>::new_from_slice(key) {
        Ok(mut mac) => {
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        }
        // O HMAC aceita chave de qualquer tamanho: este ramo não acontece.
        Err(_) => Vec::new(),
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Escrever numa `String` não falha.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    //! Os exemplos de "Signature Calculations for the Authorization Header" da documentação
    //! do Amazon S3 (credenciais fictícias da própria AWS).

    use super::*;

    const CREDENTIALS: Credentials<'static> = Credentials {
        access_key_id: "AKIAIOSFODNN7EXAMPLE",
        secret_access_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
    };
    const SCOPE: Scope<'static> = Scope { region: "us-east-1", service: "s3" };
    const DATE: &str = "20130524T000000Z";
    const HOST: &str = "examplebucket.s3.amazonaws.com";

    fn signature(request: &SignedRequest<'_>) -> String {
        let auth = authorization(&CREDENTIALS, &SCOPE, DATE, request);
        auth.rsplit_once("Signature=").map(|(_, sig)| sig.to_owned()).unwrap_or_default()
    }

    /// O exemplo de "Authenticating Requests: Using Query Parameters" da documentação do S3.
    #[test]
    fn presigned_get_matches_the_aws_example() {
        let url = presign(
            &CREDENTIALS,
            &SCOPE,
            DATE,
            &Presigned { method: "GET", host: HOST, path: "/test.txt", expires_secs: 86_400, headers: &[], extra: &[] },
        );
        assert_eq!(
            url,
            "/test.txt?X-Amz-Algorithm=AWS4-HMAC-SHA256\
             &X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request\
             &X-Amz-Date=20130524T000000Z&X-Amz-Expires=86400&X-Amz-SignedHeaders=host\
             &X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
        );
    }

    /// Com parâmetros `response-*` (aspas, `;`, `%`, `'` e `*` no valor). O exemplo da AWS não
    /// tem nenhum; este vetor saiu de uma implementação independente da SigV4 em Python, só com a
    /// biblioteca padrão (`hmac`, `hashlib` e `urllib.parse.quote(v, safe="-_.~")`).
    #[test]
    fn presigned_get_signs_and_encodes_the_response_parameters() {
        let disposition = "attachment; filename=\"relat_rio 100%.csv\"; filename*=UTF-8''relat%C3%B3rio%20100%25.csv";
        let url = presign(
            &CREDENTIALS,
            &SCOPE,
            DATE,
            &Presigned {
                method: "GET",
                host: HOST,
                path: "/relatorios/2026.csv",
                expires_secs: 300,
                headers: &[],
                extra: &[("response-content-disposition", disposition), ("response-cache-control", "no-store")],
            },
        );
        assert_eq!(
            url,
            "/relatorios/2026.csv?X-Amz-Algorithm=AWS4-HMAC-SHA256\
             &X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request\
             &X-Amz-Date=20130524T000000Z&X-Amz-Expires=300&X-Amz-SignedHeaders=host\
             &response-cache-control=no-store\
             &response-content-disposition=attachment%3B%20filename%3D%22relat_rio%20100%25.csv%22%3B%20\
             filename%2A%3DUTF-8%27%27relat%25C3%25B3rio%2520100%2525.csv\
             &X-Amz-Signature=0263515e99d7bd439be367dc008289df215015ec4df04e87f0d78b621a203665"
        );
    }

    /// Um `PUT` com cabeçalhos assinados além do `host` (ADR 0453); o vetor saiu da mesma
    /// implementação independente em Python do teste anterior.
    #[test]
    fn presigned_put_signs_the_extra_headers() {
        let url = presign(
            &CREDENTIALS,
            &SCOPE,
            DATE,
            &Presigned {
                method: "PUT",
                host: HOST,
                path: "/avatars/foto.png",
                expires_secs: 900,
                headers: &[
                    ("content-length", "5"),
                    ("content-type", "application/octet-stream"),
                    ("if-none-match", "*"),
                ],
                extra: &[],
            },
        );
        assert_eq!(
            url,
            "/avatars/foto.png?X-Amz-Algorithm=AWS4-HMAC-SHA256\
             &X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request\
             &X-Amz-Date=20130524T000000Z&X-Amz-Expires=900\
             &X-Amz-SignedHeaders=content-length%3Bcontent-type%3Bhost%3Bif-none-match\
             &X-Amz-Signature=4e8b58632ccf8a9821240e84c400e4ac416f5312e97e2e54c7bd69f9e85726cc"
        );
    }

    #[test]
    fn get_object_with_a_range() {
        let request = SignedRequest {
            method: "GET",
            path: "/test.txt",
            query: &[],
            headers: &[
                ("Host", HOST),
                ("Range", "bytes=0-9"),
                ("x-amz-content-sha256", EMPTY_PAYLOAD_SHA256),
                ("x-amz-date", DATE),
            ],
            payload_sha256: EMPTY_PAYLOAD_SHA256,
        };
        assert_eq!(
            authorization(&CREDENTIALS, &SCOPE, DATE, &request),
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, \
             SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, \
             Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn put_object_encodes_the_path_and_signs_the_payload_hash() {
        let payload = sha256_hex(b"Welcome to Amazon S3.");
        assert_eq!(payload, "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072");
        let request = SignedRequest {
            method: "PUT",
            path: "/test$file.text",
            query: &[],
            headers: &[
                ("Date", "Fri, 24 May 2013 00:00:00 GMT"),
                ("Host", HOST),
                ("x-amz-date", DATE),
                ("x-amz-storage-class", "REDUCED_REDUNDANCY"),
                ("x-amz-content-sha256", &payload),
            ],
            payload_sha256: &payload,
        };
        assert_eq!(signature(&request), "98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd");
    }

    #[test]
    fn a_query_parameter_without_value_is_signed_with_an_empty_value() {
        let request = SignedRequest {
            method: "GET",
            path: "/",
            query: &[("lifecycle", "")],
            headers: &[("Host", HOST), ("x-amz-content-sha256", EMPTY_PAYLOAD_SHA256), ("x-amz-date", DATE)],
            payload_sha256: EMPTY_PAYLOAD_SHA256,
        };
        assert_eq!(signature(&request), "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543");
    }

    #[test]
    fn query_parameters_are_sorted_by_name() {
        let request = SignedRequest {
            method: "GET",
            path: "",
            query: &[("prefix", "J"), ("max-keys", "2")],
            headers: &[("Host", HOST), ("x-amz-content-sha256", EMPTY_PAYLOAD_SHA256), ("x-amz-date", DATE)],
            payload_sha256: EMPTY_PAYLOAD_SHA256,
        };
        assert_eq!(signature(&request), "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7");
    }

    #[test]
    fn amz_date_is_the_utc_basic_format() {
        assert_eq!(amz_date(1_369_353_600), DATE);
        assert_eq!(amz_date(0), "19700101T000000Z");
        assert_eq!(amz_date(951_825_599), "20000229T115959Z", "29 de fevereiro de um ano bissexto");
        assert_eq!(amz_date(1_798_761_599), "20261231T235959Z");
    }

    #[test]
    fn encoding_keeps_only_unreserved_bytes() {
        assert_eq!(encode("a b/ç~.-_", Slash::Keep), "a%20b/%C3%A7~.-_");
        assert_eq!(encode("a/b+c=", Slash::Encode), "a%2Fb%2Bc%3D");
        assert_eq!(collapse("  a   b  "), "a b");
    }
}
