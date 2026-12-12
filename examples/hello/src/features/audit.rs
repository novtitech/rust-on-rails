//! Jobs em segundo plano (ADR 0022): a action grava o pedido e enfileira um job na mesma
//! transação; o worker (`hello worker`) grava a entrada de auditoria depois.

use std::time::Duration;

use rors::prelude::*;
use rors::serde::{Deserialize, Serialize};

/// Grava uma entrada de auditoria. Mensagens especiais simulam falhas, para os testes.
#[derive(Debug, Job, Serialize, Deserialize)]
#[serde(crate = "rors::serde", deny_unknown_fields)]
#[job(queue = "audit", max_attempts = 3)]
pub struct RecordAudit {
    pub message: String,
}

impl Perform for RecordAudit {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        match self.message.as_str() {
            "falhar" => return Err(JobError::new("falha simulada")),
            "demorar" => tokio::time::sleep(Duration::from_secs(30)).await,
            // Errado de propósito: código bloqueante deveria ir em `spawn_blocking`.
            "bloquear" => std::thread::sleep(Duration::from_secs(3)),
            "entrar em pânico" => {
                #[expect(clippy::panic, reason = "exemplo: um pânico no job vira tentativa falha")]
                {
                    panic!("pânico simulado")
                }
            }
            _ => {}
        }
        let message = self.message;
        sql!("INSERT INTO audit_entries (message) VALUES ({message})").execute(&ctx.db()).await?;
        Ok(())
    }
}

/// Grava na auditoria o escopo de tenant em que o job rodou (ADR 0390): o enfileirado dentro de
/// `with_tenant` roda no mesmo tenant.
#[derive(Debug, Job, Serialize, Deserialize)]
#[serde(crate = "rors::serde", deny_unknown_fields)]
#[job(queue = "audit", max_attempts = 1)]
pub struct RecordTenant {
    pub label: String,
}

impl Perform for RecordTenant {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        let message = format!("{}: {:?}", self.label, rors::record::tenant::current());
        RecordAudit { message }.perform(ctx).await
    }
}

/// Como [`RecordAudit`], mas sem cópia: a mesma mensagem enfileirada de novo em até 10 minutos,
/// com a anterior ainda na fila, reaproveita o job que já está lá (ADR 0045).
#[derive(Debug, Job, Serialize, Deserialize)]
#[serde(crate = "rors::serde", deny_unknown_fields)]
#[job(queue = "audit", max_attempts = 1, unique_for = "10m")]
pub struct RecordAuditOnce {
    pub message: String,
}

impl Perform for RecordAuditOnce {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        if self.message == "falhar" {
            return Err(JobError::new("falha simulada"));
        }
        RecordAudit { message: self.message }.perform(ctx).await
    }
}

/// Registro urgente: na fila `audit`, sai antes dos registros comuns já prontos (ADR 0080).
#[derive(Debug, Job, Serialize, Deserialize)]
#[serde(crate = "rors::serde", deny_unknown_fields)]
#[job(queue = "audit", priority = 10)]
pub struct RecordAuditUrgent {
    pub message: String,
}

impl Perform for RecordAuditUrgent {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        RecordAudit { message: self.message }.perform(ctx).await
    }
}

/// Fechamento diário da auditoria, enfileirado pelo agendador às 03:00 UTC (ADR 0046).
#[derive(Debug, Default, Job, Serialize, Deserialize)]
#[serde(crate = "rors::serde")]
#[job(queue = "audit", cron = "0 3 * * *")]
pub struct NightlyAudit;

impl Perform for NightlyAudit {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        RecordAudit { message: "fechamento diário".into() }.perform(ctx).await
    }
}

#[derive(Debug, Deserialize)]
#[serde(crate = "rors::serde", deny_unknown_fields)]
pub struct AuditForm {
    pub message: String,
}

/// Enfileira a gravação da auditoria e responde na hora com o id do job.
#[action(POST "/auditoria", name = "audit.create", skip_authz = "exemplo de job")]
pub async fn create(ctx: Ctx, Json(form): Json<AuditForm>) -> Result<(StatusCode, Json<rors::serde_json::Value>)> {
    Validation::new()
        .check("message", !form.message.trim().is_empty() && form.message.len() <= 200, "precisa ter de 1 a 200 bytes")
        .finish()?;
    let id = RecordAudit { message: form.message }
        .enqueue(&ctx.db())
        .await
        .map_err(|e| AppError::internal(e.to_string()))?;
    Ok((StatusCode::ACCEPTED, Json(rors::serde_json::json!({ "job_id": id }))))
}

/// Evento de domínio (ADR 0346): alguém pediu um registro de auditoria. Cada assinante abaixo
/// recebe a sua entrega, na fila dele.
#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "rors::serde", deny_unknown_fields)]
pub struct AuditRequested {
    pub message: String,
}

impl rors::jobs::Event for AuditRequested {
    const NAME: &'static str = "audit.Requested";
}

/// Assinante com o nome padrão (caminho da função): grava o registro.
#[subscriber]
async fn record_requested(ctx: Ctx, event: AuditRequested) -> Result<(), JobError> {
    RecordAudit { message: format!("registrado: {}", event.message) }.perform(ctx).await
}

/// Assinante com nome fixo, que sobrevive a mudanças de módulo, e entregas na fila `audit`
/// (ADR 0347). Falha com a mensagem `falhar`, para mostrar que a falha de um assinante não
/// repete os outros.
#[subscriber(name = "audit.notify_requested", queue = "audit")]
async fn notify_requested(ctx: Ctx, event: AuditRequested) -> Result<(), JobError> {
    if event.message == "falhar" {
        return Err(JobError::new("aviso simulado falhou"));
    }
    RecordAudit { message: format!("avisado: {}", event.message) }.perform(ctx).await
}
