//! Utilitários de teste: sobe a aplicação em memória, sem abrir portas.
//!
//! ```ignore
//! let app = TestApp::new(my_app::app());
//! app.get("/products").await.assert_status(StatusCode::OK);
//! ```

#![expect(
    clippy::panic,
    clippy::expect_used,
    reason = "utilitário de teste: uma falha deve abortar o teste com mensagem clara"
)]

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use rors_core::{Ctx, JobsAdmin, JobsRun};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tower::ServiceExt;

use crate::app::{App, AppBuilder};

/// Aplicação em memória para testes de integração.
#[derive(Debug)]
pub struct TestApp {
    app: App,
    router: Router,
}

impl TestApp {
    /// Faz o boot no ambiente `test`.
    ///
    /// # Panics
    ///
    /// Se o boot falhar (configuração, serviços ou rotas inválidos), com a mensagem completa.
    pub fn new(builder: AppBuilder) -> Self {
        Self::in_env(builder, "test")
    }

    /// Faz o boot em outro ambiente, para testar o que muda fora de `test`, como uma policy
    /// que só libera em `development` e `test`. A configuração é a desse ambiente: passe o que
    /// ele exige (como `RORS__DATABASE__URL`) por `AppBuilder::env_vars`.
    ///
    /// ```ignore
    /// let vars = [("RORS__DATABASE__URL", "sqlite::memory:")];
    /// let app = TestApp::in_env(minha_app::app().env_vars(vars), "staging");
    /// ```
    ///
    /// # Panics
    ///
    /// Se o boot falhar, com a mensagem completa.
    pub fn in_env(builder: AppBuilder, env: &str) -> Self {
        let app = builder.env(env).build().unwrap_or_else(|e| panic!("falha no boot da aplicação de teste:\n{e}"));
        let router = app.router();
        Self { app, router }
    }

    pub fn app(&self) -> &App {
        &self.app
    }

    pub fn ctx(&self) -> &Ctx {
        self.app.ctx()
    }

    /// Executa agora os jobs vencidos de todas as filas, um por vez, até não sobrar nenhum
    /// (no máximo 1000 execuções). Jobs que falham voltam à fila agendados para depois, por
    /// isso não rodam de novo na mesma chamada.
    ///
    /// # Panics
    ///
    /// Se a aplicação não chama `.jobs()` ou se a fila não pode ser lida.
    pub async fn perform_jobs(&self) -> JobsRun {
        let admin = self.ctx().try_get::<dyn JobsAdmin>().unwrap_or_else(|| panic!("{}", crate::jobs::MISSING));
        admin.run_due(self.ctx().clone(), 1000).await.unwrap_or_else(|e| panic!("falha ao executar os jobs: {e}"))
    }

    /// Uma passada do agendador dos jobs com `cron` (ADR 0046) como se o relógio marcasse
    /// `at`: enfileira os jobs cujo último horário até `at` ainda não foi enfileirado e devolve
    /// quantos. Na primeira passada, cada job só é registrado e espera o horário seguinte.
    ///
    /// # Panics
    ///
    /// Sem `.jobs()`, ou se o agendador falhar (a tabela `rors_job_schedules` existe?).
    pub async fn enqueue_scheduled_jobs_at(&self, at: std::time::SystemTime) -> usize {
        let admin = self.ctx().try_get::<dyn JobsAdmin>().unwrap_or_else(|| panic!("{}", crate::jobs::MISSING));
        let ms =
            at.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        admin.enqueue_scheduled_at(ms).await.unwrap_or_else(|e| panic!("falha do agendador: {e}"))
    }

    /// Um cliente com sessão: guarda os cookies das respostas, como um navegador, e devolve o
    /// `XSRF-TOKEN` em `X-XSRF-TOKEN`, como o cliente do Inertia. Use-o para testar o que exige
    /// login.
    ///
    /// ```ignore
    /// let ana = app.client();
    /// ana.post_json("/session", &json!({ "email": "ana@example.com", "password": SENHA })).await;
    /// ana.get("/me").await.assert_status(StatusCode::OK);
    /// ```
    pub fn client(&self) -> TestClient<'_> {
        TestClient { app: self, cookies: std::sync::Mutex::default() }
    }

    pub async fn get(&self, uri: &str) -> TestResponse {
        self.request(Request::get(uri).body(Body::empty()).expect("requisição válida")).await
    }

    pub async fn delete(&self, uri: &str) -> TestResponse {
        self.request(Request::delete(uri).body(Body::empty()).expect("requisição válida")).await
    }

    pub async fn post_json<T: Serialize>(&self, uri: &str, body: &T) -> TestResponse {
        self.send_json(Method::POST, uri, body).await
    }

    pub async fn put_json<T: Serialize>(&self, uri: &str, body: &T) -> TestResponse {
        self.send_json(Method::PUT, uri, body).await
    }

    pub async fn patch_json<T: Serialize>(&self, uri: &str, body: &T) -> TestResponse {
        self.send_json(Method::PATCH, uri, body).await
    }

    async fn send_json<T: Serialize>(&self, method: Method, uri: &str, body: &T) -> TestResponse {
        self.request(json_request(method, uri, body)).await
    }

    pub async fn request(&self, req: Request<Body>) -> TestResponse {
        let response = self.router.clone().oneshot(req).await.expect("o roteador do Axum é infalível");
        let status = response.status();
        let headers = response.headers().clone();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.expect("corpo legível");
        TestResponse { status, headers, body }
    }
}

fn json_request<T: Serialize>(method: Method, uri: &str, body: &T) -> Request<Body> {
    let bytes = serde_json::to_vec(body).expect("corpo serializável");
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(bytes))
        .expect("requisição válida")
}

/// Cliente de teste com sessão, criado por [`TestApp::client`]: cada um é um navegador, com os
/// próprios cookies.
#[derive(Debug)]
pub struct TestClient<'a> {
    app: &'a TestApp,
    cookies: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
}

impl TestClient<'_> {
    pub async fn get(&self, uri: &str) -> TestResponse {
        self.request(Request::get(uri).body(Body::empty()).expect("requisição válida")).await
    }

    pub async fn delete(&self, uri: &str) -> TestResponse {
        self.request(Request::delete(uri).body(Body::empty()).expect("requisição válida")).await
    }

    pub async fn post_json<T: Serialize>(&self, uri: &str, body: &T) -> TestResponse {
        self.request(json_request(Method::POST, uri, body)).await
    }

    pub async fn put_json<T: Serialize>(&self, uri: &str, body: &T) -> TestResponse {
        self.request(json_request(Method::PUT, uri, body)).await
    }

    pub async fn patch_json<T: Serialize>(&self, uri: &str, body: &T) -> TestResponse {
        self.request(json_request(Method::PATCH, uri, body)).await
    }

    /// Envia `req` com os cookies guardados e o token contra CSRF, e guarda os cookies da
    /// resposta (um cookie com `Max-Age=0` ou vazio é apagado).
    pub async fn request(&self, mut req: Request<Body>) -> TestResponse {
        {
            let cookies = self.cookies.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if !cookies.is_empty() {
                let line: Vec<String> = cookies.iter().map(|(k, v)| format!("{k}={v}")).collect();
                let value = header::HeaderValue::from_str(&line.join("; ")).expect("cookies válidos");
                req.headers_mut().insert(header::COOKIE, value);
            }
            if let Some(token) = cookies.get("XSRF-TOKEN") {
                let value = header::HeaderValue::from_str(token).expect("token válido");
                req.headers_mut().insert("x-xsrf-token", value);
            }
        }
        let res = self.app.request(req).await;
        let mut cookies = self.cookies.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for line in res.headers.get_all(header::SET_COOKIE).iter().filter_map(|v| v.to_str().ok()) {
            let Some((name, value)) = line.split(';').next().and_then(|c| c.split_once('=')) else {
                continue;
            };
            let (name, value) = (name.trim(), value.trim());
            let expired = line.split(';').any(|attr| attr.trim().eq_ignore_ascii_case("max-age=0"));
            if value.is_empty() || expired {
                cookies.remove(name);
            } else {
                cookies.insert(name.to_owned(), value.to_owned());
            }
        }
        drop(cookies);
        res
    }

    /// O valor guardado do cookie `name`.
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.cookies.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(name).cloned()
    }
}

/// Resposta capturada em um teste.
#[derive(Debug, Clone)]
pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl TestResponse {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// # Panics
    ///
    /// Se o corpo não for JSON compatível com `T`.
    pub fn json<T: DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("corpo não é o JSON esperado ({e}):\n{}", self.text()))
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    /// Valor do cookie `name` definido pela resposta (`Set-Cookie`); o último, se houver mais
    /// de um. Um cookie apagado (`Max-Age=0`) aparece com valor vazio.
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.headers
            .get_all(axum::http::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .filter_map(|v| v.split(';').next()?.split_once('='))
            .rfind(|(k, _)| k.trim() == name)
            .map(|(_, v)| v.trim().to_owned())
    }

    /// Código estável de um corpo problem+json (`RORS-WEB-404`…).
    pub fn problem_code(&self) -> Option<String> {
        serde_json::from_slice::<serde_json::Value>(&self.body).ok()?.get("code")?.as_str().map(str::to_owned)
    }

    /// # Panics
    ///
    /// Se o status for diferente, mostrando o corpo recebido.
    #[track_caller]
    pub fn assert_status(self, expected: StatusCode) -> Self {
        assert_eq!(self.status, expected, "status inesperado; corpo:\n{}", self.text());
        self
    }
}
