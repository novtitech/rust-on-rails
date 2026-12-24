//! Documentação do RoRs embutida no binário (`docs_search`, `docs_get`, `rors://docs/{id}`).
//!
//! O agente consulta a documentação **da versão instalada**, não a que o modelo lembra.

/// Um documento de `docs/`.
#[derive(Debug)]
pub(crate) struct Doc {
    /// Caminho em `docs/` sem a extensão, ex.: `14-ia-nativa` ou `decisoes/0008-schema-e-sql-verificado`.
    pub(crate) id: &'static str,
    pub(crate) text: &'static str,
}

impl Doc {
    /// Título: o primeiro `# ` do documento.
    pub(crate) fn title(&self) -> &'static str {
        self.text.lines().find_map(|l| l.strip_prefix("# ")).unwrap_or(self.id).trim()
    }
}

macro_rules! docs {
    ($($id:literal),* $(,)?) => {
        &[$(Doc { id: $id, text: include_str!(concat!("../../../../docs/", $id, ".md")) }),*]
    };
}

/// Todos os documentos, na ordem do índice.
pub(crate) const DOCS: &[Doc] = docs![
    "README",
    "01-visao-geral",
    "02-analise-arquitetural",
    "03-arquitetura-interna",
    "04-camada-de-dados",
    "05-frontend",
    "06-estrutura-de-pastas",
    "07-cli",
    "08-sistema-web",
    "09-seguranca",
    "10-observabilidade",
    "11-deploy",
    "12-comparativo",
    "13-roadmap",
    "14-ia-nativa",
    "15-nosql-e-event-store",
    "16-mensageria",
    "17-configuracao-e-modularidade",
    "decisoes/README",
    "decisoes/0001-arquitetura-de-fatias-progressivas",
    "decisoes/0002-governanca-com-agentes-de-ia",
    "decisoes/0003-fundacao-da-camada-de-dados",
    "decisoes/0004-records-e-changesets",
    "decisoes/0005-query-builder-e-colunas-tipadas",
    "decisoes/0006-associacoes",
    "decisoes/0007-geradores-de-dados",
    "decisoes/0008-schema-e-sql-verificado",
    "decisoes/0009-servidor-mcp-do-projeto",
    "decisoes/0010-skills-essenciais",
    "decisoes/0011-memoria-versionada",
    "decisoes/0012-protecoes-http-padrao",
    "decisoes/0013-limite-de-requisicoes",
    "decisoes/0014-senhas-argon2id",
    "decisoes/0015-bridge-servidor",
    "decisoes/0016-contratos-typescript",
    "decisoes/0017-frontend-no-rors-new",
    "decisoes/0018-sessoes-e-token-csrf",
    "decisoes/0019-sessoes-no-banco",
    "decisoes/0020-gerador-de-autenticacao",
    "decisoes/0021-rors-react-no-projeto",
    "decisoes/0022-jobs-no-banco",
    "decisoes/0023-mailer",
    "decisoes/0024-redefinicao-de-senha",
    "decisoes/0025-policies-e-check-authz",
    "decisoes/0026-i18n-fluent",
    "decisoes/0027-https-hibrido",
    "decisoes/0028-metricas-prometheus",
    "decisoes/0029-readiness",
    "decisoes/0030-dockerfile-gerado",
    "decisoes/0031-rors-build",
    "decisoes/0032-unidades-systemd",
    "decisoes/0033-deploy-onprem",
    "decisoes/0034-metricas-de-jobs-e-banco",
    "decisoes/0035-painel-de-desenvolvimento",
    "decisoes/0036-consultas-por-requisicao-e-n-mais-1",
    "decisoes/0037-preview-de-emails-no-painel",
    "decisoes/0038-rors-proxy",
    "decisoes/0039-deploy-sem-janela-pelo-proxy",
    "decisoes/0040-unidade-systemd-do-proxy",
    "decisoes/0041-https-no-proxy",
    "decisoes/0042-generate-scaffold",
    "decisoes/0043-lint-de-migrations",
    "decisoes/0044-generate-api",
    "decisoes/0045-unicidade-de-jobs",
    "decisoes/0046-jobs-agendados-cron",
    "decisoes/0047-i18n-ts",
    "decisoes/0048-templates-de-email",
    "decisoes/0049-generate-mailer",
    "decisoes/0050-generate-job",
    "decisoes/0051-rors-server-com-reinicio",
    "decisoes/0052-rors-test",
    "decisoes/0053-ciclo-de-vida-do-banco",
    "decisoes/0054-explain-action-e-model",
    "decisoes/0055-check-boundaries",
    "decisoes/0056-benchmark-de-overhead",
    "decisoes/0057-architecture-e-slice-toml-gerado",
    "decisoes/0058-bootstrap-do-host",
    "decisoes/0059-medicao-do-fluxo-de-desenvolvimento",
    "decisoes/0060-actions-com-tipo-apagado",
    "decisoes/0061-rors-bench-de-produtividade",
    "decisoes/0062-alocacoes-por-requisicao",
    "decisoes/0063-recarga-de-certificados-no-proxy",
    "decisoes/0064-acme-no-proxy",
    "decisoes/0065-firewall-e-node-exporter-no-bootstrap",
    "decisoes/0066-e-commerce-de-referencia",
    "decisoes/0067-factories-geradas",
    "decisoes/0068-check-sql",
    "decisoes/0069-db-console",
    "decisoes/0070-body-depois-da-autorizacao",
    "decisoes/0071-scaffold-com-dono",
    "decisoes/0072-paginacao-por-cursor",
    "decisoes/0073-tokens-de-api",
    "decisoes/0074-json-schema-dos-contratos",
    "decisoes/0075-documento-openapi",
    "decisoes/0076-enums-gravados-como-texto",
    "decisoes/0077-idioma-por-query-e-sessao",
    "decisoes/0078-check-i18n",
    "decisoes/0079-escopos-encadeaveis",
    "decisoes/0080-prioridade-de-jobs",
    "decisoes/0081-has-many-through",
    "decisoes/0082-escopo-e-ordem-de-associacoes",
    "decisoes/0083-rors-impact",
    "decisoes/0084-contador-de-n-mais-1",
    "decisoes/0085-update-all",
    "decisoes/0086-agregacoes-simples",
    "decisoes/0087-lotes",
    "decisoes/0088-upsert",
    "decisoes/0089-insert-all",
    "decisoes/0090-projecoes-tipadas",
    "decisoes/0091-group-by",
    "decisoes/0092-having",
    "decisoes/0093-count-distinct",
    "decisoes/0094-in-query",
    "decisoes/0095-sql-por-dialeto",
    "decisoes/0096-explain",
    "decisoes/0097-for-update",
    "decisoes/0098-exists-por-has-e-in-query",
    "decisoes/0099-preload-aninhado",
    "decisoes/0100-limit-per",
    "decisoes/0101-indice-concorrente",
    "decisoes/0102-lint-de-records",
    "decisoes/0103-migrations-de-dados",
    "decisoes/0104-generate-data-migration",
    "decisoes/0105-cursor-por-outra-coluna",
    "decisoes/0106-preload-filtrado",
    "decisoes/0107-join-load",
    "decisoes/0108-funcoes-de-janela",
    "decisoes/0109-token-csrf-em-formularios",
    "decisoes/0110-verify-impact",
    "decisoes/0111-duracao-das-operacoes-no-banco",
    "decisoes/0112-contadores-de-jobs",
    "decisoes/0113-isencao-de-csrf-com-sessao",
    "decisoes/0114-rors-server-no-worker",
    "decisoes/0115-join-load-has-one",
    "decisoes/0116-join-load-com-with",
    "decisoes/0117-permissions-policy",
    "decisoes/0118-trusted-types",
    "decisoes/0119-relatorio-de-violacoes-da-csp",
    "decisoes/0120-penalidade-exponencial",
    "decisoes/0121-limite-por-action",
    "decisoes/0122-ferramentas-mcp-desligadas",
    "decisoes/0123-skills-desligadas",
    "decisoes/0124-orcamento-de-tamanho-de-arquivo",
    "decisoes/0125-orcamento-de-tamanho-de-funcao",
    "decisoes/0126-agents-md-da-fatia",
    "decisoes/0127-adaptadores-copilot-e-cursor",
    "decisoes/0128-agents-md-do-frontend",
    "decisoes/0129-zonas-protegidas",
    "decisoes/0130-codeowners-das-zonas-protegidas",
    "decisoes/0131-pacote-de-contexto",
    "decisoes/0132-relatorio-de-proveniencia",
    "decisoes/0133-consolidacao-de-memorias",
    "decisoes/0134-rors-fix",
    "decisoes/0135-testes-exigidos-por-tipo-de-mudanca",
    "decisoes/0136-log-de-auditoria",
    "decisoes/0137-check-security",
    "decisoes/0138-coep",
    "decisoes/0139-body-limit-por-action",
    "decisoes/0140-timeout-por-action",
    "decisoes/0141-rate-limit-por-action",
    "decisoes/0142-limite-de-requisicoes-simultaneas",
    "decisoes/0143-cors",
    "decisoes/0144-db-query-somente-leitura",
    "decisoes/0145-previews-de-email",
    "decisoes/0146-assunto-de-email-traduzido",
    "decisoes/0147-docker-compose-de-desenvolvimento",
    "decisoes/0148-soft-delete",
    "decisoes/0149-cors-expose-headers",
    "decisoes/0150-many-to-many",
    "decisoes/0151-rate-limit-por-token",
    "decisoes/0152-logs-tail",
    "decisoes/0153-traces-search",
    "decisoes/0154-belongs-to-poly",
    "decisoes/0155-join-tipado",
    "decisoes/0156-indice-na-coluna",
    "decisoes/0157-replica-de-leitura",
    "decisoes/0158-changeset-aninhado",
    "decisoes/0159-lint-de-sql-com-coluna-apagada",
    "decisoes/0160-rate-limit-por-parametro",
    "decisoes/0161-explain-analyze",
    "decisoes/0162-gravacao-aninhada",
    "decisoes/0163-etag",
    "decisoes/0164-deprecation-e-sunset",
    "decisoes/0165-metricas-de-runtime",
    "decisoes/0166-if-match",
    "decisoes/0167-idempotency-key",
    "decisoes/0168-campos-esparsos",
    "decisoes/0169-client-ip",
    "decisoes/0170-respostas-rest",
    "decisoes/0171-plano-no-painel",
    "decisoes/0172-query-plan-no-mcp",
    "decisoes/0173-cookies",
    "decisoes/0174-extrator-idempotency-key",
    "decisoes/0175-idempotency-key-no-openapi",
    "decisoes/0176-cabecalho-forwarded",
    "decisoes/0177-resposta-download",
    "decisoes/0178-link-da-paginacao",
    "decisoes/0179-ordenacao-pedida-pelo-cliente",
    "decisoes/0180-filtros-pedidos-pelo-cliente",
    "decisoes/0181-quebra-de-compatibilidade-do-openapi",
    "decisoes/0182-negociacao-de-conteudo",
    "decisoes/0183-traceparent",
    "decisoes/0184-extrator-headers",
    "decisoes/0185-link-da-paginacao-por-pagina",
    "decisoes/0186-listas-nos-filtros",
    "decisoes/0187-link-e-status-das-tuplas-no-openapi",
    "decisoes/0188-check-security-confere-as-regras-do-boot",
    "decisoes/0189-escopos-dos-tokens-de-api",
    "decisoes/0190-papel-all",
    "decisoes/0191-redacted-debug",
    "decisoes/0192-etapa-security-no-verify",
    "decisoes/0193-ordenacao-e-paginacao-na-query-tipada",
    "decisoes/0194-filtros-na-query-tipada",
    "decisoes/0195-pagina-do-openapi",
    "decisoes/0196-api-client-ts",
    "decisoes/0197-redacao-dos-campos-dos-logs",
    "decisoes/0198-limite-de-logs-por-callsite",
    "decisoes/0199-campos-esparsos-aninhados",
    "decisoes/0200-amostragem-do-debug",
    "decisoes/0201-current-user",
    "decisoes/0202-idempotencia-compartilhada",
    "decisoes/0203-tracestate",
    "decisoes/0204-trace-no-painel",
    "decisoes/0205-baggage",
    "decisoes/0206-download-de-arquivo",
    "decisoes/0207-sticky-reads",
    "decisoes/0208-escopos-por-recurso",
    "decisoes/0209-confirmacao-de-email",
    "decisoes/0210-update-nested",
    "decisoes/0211-adaptadores-do-projeto",
    "decisoes/0212-metricas-da-aplicacao",
    "decisoes/0213-gauges-e-histogramas-da-aplicacao",
    "decisoes/0214-generate-decision",
    "decisoes/0215-generate-port",
    "decisoes/0216-generate-page",
    "decisoes/0217-generate-monitoring-prometheus",
    "decisoes/0218-generate-monitoring-grafana",
    "decisoes/0219-slos-como-codigo",
    "decisoes/0220-dashboard-de-slos",
    "decisoes/0221-crypto-inventory",
    "decisoes/0222-check-crypto",
    "decisoes/0223-security-scan",
    "decisoes/0224-deploy-k8s-kustomize",
    "decisoes/0225-keda-no-worker",
    "decisoes/0226-dashboards-como-configmap",
    "decisoes/0227-imagem-por-digest",
    "decisoes/0228-gateway-api",
    "decisoes/0229-external-secrets",
    "decisoes/0230-testes-de-fumaca-no-deploy",
    "decisoes/0231-worker-queues",
    "decisoes/0232-grupos-de-worker-no-k8s",
    "decisoes/0233-grupos-de-worker-no-systemd",
    "decisoes/0234-sbom-no-rors-build",
    "decisoes/0235-cbom-no-rors-build",
    "decisoes/0236-escala-do-web-por-rps",
    "decisoes/0237-canary-com-argo-rollouts",
    "decisoes/0238-rors-build-target",
    "decisoes/0239-plataforma-no-deploy-onprem",
    "decisoes/0240-espera-por-conexao-do-pool",
    "decisoes/0241-pnpm-audit-no-security-scan",
    "decisoes/0242-security-scan-no-mcp",
    "decisoes/0243-check-crypto-fora-de-src",
    "decisoes/0244-recarga-do-certificado-no-https-embutido",
    "decisoes/0245-reinicios-anotados-nos-dashboards",
    "decisoes/0246-versao-do-app-nas-metricas",
    "decisoes/0247-commit-no-binario",
    "decisoes/0248-commit-na-imagem-docker",
    "decisoes/0249-rotulos-oci-na-imagem",
    "decisoes/0250-versao-e-commit-no-log-de-inicio",
    "decisoes/0251-versao-e-commit-no-inicio-do-worker",
    "decisoes/0252-action-e-fatia-nas-metricas-http",
    "decisoes/0253-slo-por-fatia-tipo-e-action",
    "decisoes/0254-paineis-por-fatia",
    "decisoes/0255-n-mais-1-por-fatia",
    "decisoes/0256-variavel-de-fatia-no-dashboard",
    "decisoes/0257-check-crypto-no-workspace",
    "decisoes/0258-check-security-no-workspace",
    "decisoes/0259-orcamentos-no-workspace",
    "decisoes/0260-props-compartilhadas",
    "decisoes/0261-flash",
    "decisoes/0262-layout-com-flash-no-projeto",
    "decisoes/0263-flash-no-scaffold",
    "decisoes/0264-usuario-nas-props-compartilhadas",
    "decisoes/0265-partial-reload",
    "decisoes/0266-props-adiadas",
    "decisoes/0267-contexto-de-agentes-do-bridge",
    "decisoes/0268-flash-nas-actions-de-conta",
    "decisoes/0269-usuario-e-sair-no-layout",
    "decisoes/0270-enums-com-dados-nos-contratos",
    "decisoes/0271-flatten-nos-contratos",
    "decisoes/0272-genericos-nos-contratos",
    "decisoes/0273-gravacao-aninhada-em-niveis",
    "decisoes/0274-agregacoes-no-join",
    "decisoes/0275-paginate-no-join",
    "decisoes/0276-group-by-no-join",
    "decisoes/0277-having-no-join",
    "decisoes/0278-ordem-por-agregacao",
    "decisoes/0279-or-e-not-no-having",
    "decisoes/0280-reload",
    "decisoes/0281-exists-e-preload",
    "decisoes/0282-join-por-has-many",
    "decisoes/0283-versao-e-commit-em-todo-evento",
    "decisoes/0284-prop-adiada-no-generate-page",
    "decisoes/0285-servico-ambiente-e-papel-em-todo-evento",
    "decisoes/0286-trace-e-request-id-na-raiz-do-log",
    "decisoes/0287-join-por-has-one",
    "decisoes/0288-join-por-many-to-many",
    "decisoes/0289-join-por-has-many-through",
    "decisoes/0290-ordem-por-tupla",
    "decisoes/0291-tupla-na-ordem-depois-do-select",
    "decisoes/0292-tupla-na-ordem-da-janela",
    "decisoes/0293-last-event-id-e-sse-sem-buffer",
    "decisoes/0294-jsdoc-das-variantes-nos-contratos",
    "decisoes/0295-quebras-nas-variantes-dos-enums",
    "decisoes/0296-flatten-num-option-nos-contratos",
    "decisoes/0297-lifetimes-nos-contratos",
    "decisoes/0298-status-e-texto-nos-testes-de-fumaca",
    "decisoes/0299-build-com-mudancas-nas-metricas",
    "decisoes/0300-limites-de-replicas-do-web-no-k8s",
    "decisoes/0301-limites-de-replicas-do-worker-no-keda",
    "decisoes/0302-recursos-dos-conteineres-no-k8s",
    "decisoes/0303-build-com-mudancas-nos-logs",
    "decisoes/0304-recursos-do-job-da-migracao",
    "decisoes/0305-link-first-na-paginacao-por-cursor",
    "decisoes/0306-passos-do-canary",
    "decisoes/0307-versao-no-exemplo-ecommerce",
    "decisoes/0308-build-com-mudancas-na-imagem",
    "decisoes/0309-campos-esparsos-no-generate-api",
    "decisoes/0310-mensagens-de-conta-no-ftl",
    "decisoes/0311-recursos-proprios-da-migracao",
    "decisoes/0312-pausa-manual-no-canary",
    "decisoes/0313-deploy-recusa-build-com-mudancas",
    "decisoes/0314-recursos-por-grupo-de-worker",
    "decisoes/0315-replicas-por-grupo-de-worker",
    "decisoes/0316-menu-de-navegacao-do-scaffold",
    "decisoes/0317-pagina-no-menu",
    "decisoes/0318-erros-de-conta-no-ftl",
    "decisoes/0319-globs-de-varios-niveis-no-workspace",
    "decisoes/0320-build-com-mudancas-no-inicio",
    "decisoes/0321-unidades-de-memoria-no-k8s",
    "decisoes/0322-variavel-de-fatia-no-banco",
    "decisoes/0323-listener-do-gateway",
    "decisoes/0324-glibc-no-preflight",
    "decisoes/0325-websocket-no-rors-proxy",
    "decisoes/0326-regras-impostas-e-evidencia-executavel",
    "decisoes/0327-tuneis-no-status-do-proxy",
    "decisoes/0328-depreciacao-no-rors-routes",
    "decisoes/0329-depreciacao-no-painel",
    "decisoes/0330-last-modified",
    "decisoes/0331-if-unmodified-since",
    "decisoes/0332-if-match-no-generate-api",
    "decisoes/0333-if-match-no-delete-do-generate-api",
    "decisoes/0334-depreciacao-por-action",
    "decisoes/0335-deprecated-no-api-client",
    "decisoes/0336-campos-depreciados-nos-contratos",
    "decisoes/0337-parametros-depreciados-no-openapi",
    "decisoes/0338-prazo-do-job-da-migracao",
    "decisoes/0339-lock-timeout-nas-migrations",
    "decisoes/0340-login-obrigatorio-no-idioma-da-requisicao",
    "decisoes/0341-lock-timeout-nas-migrations-de-dados",
    "decisoes/0342-last-modified-no-download",
    "decisoes/0343-segundo-join",
    "decisoes/0344-paginate-no-segundo-join",
    "decisoes/0345-select-no-segundo-join",
    "decisoes/0346-eventos-de-dominio-pela-fila-de-jobs",
    "decisoes/0347-fila-por-assinante",
    "decisoes/0348-auditoria-de-records",
    "decisoes/0349-auditoria-das-operacoes-em-massa",
    "decisoes/0350-dual-write-no-expand-contract",
    "decisoes/0351-lint-do-dual-write",
    "decisoes/0352-ator-da-auditoria-pela-sessao",
    "decisoes/0353-auditoria-do-upsert",
    "decisoes/0354-orcamento-de-javascript-por-pagina",
    "decisoes/0355-orcamento-de-css-por-pagina",
    "decisoes/0356-metricas-dos-eventos-de-dominio",
    "decisoes/0357-eventos-no-dashboard-de-jobs",
    "decisoes/0358-orcamento-medido-em-gzip",
    "decisoes/0359-coluna-json-no-record",
    "decisoes/0360-eventos-sse-tipados",
    "decisoes/0361-webhooks-recebidos-assinados",
    "decisoes/0362-entregas-de-webhook-repetidas",
    "decisoes/0363-corpo-em-fluxo",
    "decisoes/0364-anexo-no-corpo-em-fluxo",
    "decisoes/0365-tipo-json-nos-geradores",
    "decisoes/0366-entrega-de-webhook-na-transacao",
    "decisoes/0367-login-por-link",
    "decisoes/0368-tipo-da-coluna-do-dual-write",
    "decisoes/0369-deprecated-column",
    "decisoes/0370-sql-com-coluna-marcada",
    "decisoes/0371-chave-do-limitador-na-pilha",
    "decisoes/0372-nonce-da-csp-sem-alocacao",
    "decisoes/0373-escopo-de-policy",
    "decisoes/0374-extrator-load",
    "decisoes/0375-load-exige-id-na-compilacao",
    "decisoes/0376-check-authz-confere-leituras",
    "decisoes/0377-scaffold-com-dono-le-pelo-escopo",
    "decisoes/0378-referencia-com-dono-pelo-escopo",
    "decisoes/0379-permissoes-do-rbac",
    "decisoes/0380-generate-rbac",
    "decisoes/0381-revogacao-de-papel-sem-cache",
    "decisoes/0382-permissoes-de-um-papel",
    "decisoes/0383-acoes-sensiveis",
    "decisoes/0384-acoes-sensiveis-no-check-authz",
    "decisoes/0385-ator-nos-eventos-de-autorizacao",
    "decisoes/0386-escopos-por-action",
    "decisoes/0387-multi-tenant-por-linha",
    "decisoes/0388-compressao-gzip-das-respostas",
    "decisoes/0389-tenant-da-requisicao",
    "decisoes/0390-tenant-nos-jobs",
    "decisoes/0391-check-tenant",
    "decisoes/0392-tenant-nos-jobs-falhos",
    "decisoes/0393-indice-do-tenant-no-db-lint",
    "decisoes/0394-coluna-do-tenant-obrigatoria",
    "decisoes/0395-indice-unico-por-tenant",
    "decisoes/0396-jobs-do-tenant-removido",
    "decisoes/0397-jobs-discard-tenant",
    "decisoes/0398-jobs-failed-tenant",
    "decisoes/0399-jobs-retry-tenant",
    "decisoes/0400-jobs-status-tenant",
    "decisoes/0401-painel-de-jobs-por-tenant",
    "decisoes/0402-etapa-tenant-no-verify",
    "decisoes/0403-tenant-pelo-subdominio",
    "decisoes/0404-generate-tenant",
    "decisoes/0405-model-com-tenant",
    "decisoes/0406-compressao-por-action",
    "decisoes/0407-vinculos-many-to-many-no-tenant",
    "decisoes/0408-descompressao-do-corpo-da-requisicao",
    "decisoes/0409-descompressao-por-action",
    "decisoes/0410-requisicoes-do-painel-por-tenant",
    "decisoes/0411-resource-com-tenant",
    "decisoes/0412-contract-aceito-pela-marca",
    "decisoes/0413-generate-rename-column",
    "decisoes/0414-rename-column-no-mcp",
    "decisoes/0415-fase-switch-do-rename-column",
    "decisoes/0416-leituras-por-id-negadas-no-check-authz",
    "decisoes/0417-uuid-como-campo-de-record",
    "decisoes/0418-tipo-uuid-nos-geradores",
    "decisoes/0419-rate-limit-por-tenant",
    "decisoes/0420-lint-de-set-not-null",
    "decisoes/0421-lint-de-alter-column-type",
    "decisoes/0422-rate-limit-por-usuario",
    "decisoes/0423-logs-do-painel-por-tenant",
    "decisoes/0424-tenant-no-log-json",
    "decisoes/0425-lint-de-add-column-que-reescreve",
    "decisoes/0426-webhooks-enviados",
    "decisoes/0427-metricas-dos-webhooks-enviados",
    "decisoes/0428-painel-e-alerta-dos-webhooks-enviados",
    "decisoes/0429-auditoria-de-destino-aberto-a-redes-privadas",
    "decisoes/0430-check-security-lista-destino-aberto",
    "decisoes/0431-armazenamento-de-arquivos",
    "decisoes/0432-limpeza-das-sobras-do-storage",
    "decisoes/0433-gravacao-em-streaming-no-storage",
    "decisoes/0434-leitura-em-streaming-e-download-do-storage",
    "decisoes/0435-last-modified-no-download-do-storage",
    "decisoes/0436-pedidos-parciais-no-download-do-storage",
    "decisoes/0437-tipo-attachment-nos-geradores",
    "decisoes/0438-upload-multipart",
    "decisoes/0439-chave-do-attachment-presa-ao-campo",
    "decisoes/0440-upload-no-scaffold",
    "decisoes/0441-arquivo-unico-e-descartado",
    "decisoes/0442-assinatura-sigv4-propria",
    "decisoes/0443-servico-s3",
    "decisoes/0444-leitura-do-s3-em-streaming",
    "decisoes/0445-docker-no-rors-new",
    "decisoes/0446-atalhos-api-e-microservice",
    "decisoes/0447-layouts-por-pasta",
    "decisoes/0448-envio-em-partes-do-s3",
    "decisoes/0449-urls-pre-assinadas-do-s3",
    "decisoes/0450-download-pre-assinado-no-scaffold",
    "decisoes/0451-transacao-com-rollback-esperado",
    "decisoes/0452-isolamento-e-savepoints",
    "decisoes/0453-envio-direto-ao-bucket",
    "decisoes/0454-envio-direto-no-scaffold",
    "decisoes/0455-repeticao-da-transacao-em-conflito",
    "decisoes/0456-tipo-do-arquivo-pelo-conteudo",
    "decisoes/0457-tipo-do-arquivo-no-envio-direto",
    "decisoes/0458-tipos-aceitos-no-attachment",
    "decisoes/0459-upload-no-scaffold-com-dono",
    "decisoes/0460-listagem-por-prefixo-no-storage",
    "decisoes/0461-limpeza-dos-uploads-orfaos",
    "decisoes/0462-cache-em-memoria",
    "decisoes/0463-cache-no-banco",
    "decisoes/0464-fetch-com-calculo-unico",
    "decisoes/0465-teste-do-s3-num-bucket-real",
    "decisoes/0466-comando-health",
    "decisoes/0467-deploy-coolify",
    "decisoes/0468-s3-http-na-rede-interna",
    "decisoes/0469-smtp-sem-tls-na-rede-interna",
    "decisoes/0470-email-no-compose-do-coolify",
    "decisoes/0471-proxies-confiaveis-no-compose-do-coolify",
    "decisoes/0472-endpoint-publico-das-urls-assinadas",
    "decisoes/0473-sqlite-em-wal",
    "decisoes/0474-seaweedfs-no-compose-do-coolify",
    "decisoes/0475-ca-propria-do-s3",
    "decisoes/0476-ca-propria-do-smtp",
    "decisoes/0477-cache-separado-por-tenant",
    "decisoes/0478-health-live",
    "decisoes/0479-prazo-do-cache",
    "decisoes/0480-metricas-do-cache",
    "decisoes/0481-painel-e-alerta-do-cache",
    "decisoes/0482-porta-e-credenciais-do-smtp-no-compose",
];

/// O documento `id` (aceita também `docs/<id>.md`).
pub(crate) fn get(id: &str) -> Option<&'static Doc> {
    let id = id.trim().trim_start_matches("docs/");
    let id = id.strip_suffix(".md").unwrap_or(id);
    DOCS.iter().find(|d| d.id == id)
}

/// Uma seção: do título (`#`, `##`…) até o próximo título de nível igual ou maior.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Section {
    pub(crate) heading: &'static str,
    pub(crate) text: &'static str,
}

/// Seções do documento (títulos dentro de blocos de código não contam).
pub(crate) fn sections(doc: &Doc) -> Vec<Section> {
    let text = doc.text;
    // (posição, nível, título)
    let mut heads: Vec<(usize, usize, &'static str)> = Vec::new();
    let mut fenced = false;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_end();
        if trimmed.starts_with("```") {
            fenced = !fenced;
        } else if !fenced {
            let level = trimmed.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&level) && trimmed.as_bytes().get(level) == Some(&b' ') {
                heads.push((offset, level, trimmed.get(level + 1..).unwrap_or("").trim()));
            }
        }
        offset += line.len();
    }
    heads
        .iter()
        .enumerate()
        .map(|(i, &(start, level, heading))| {
            let end = heads.iter().skip(i + 1).find(|h| h.1 <= level).map_or(text.len(), |h| h.0);
            Section { heading, text: text.get(start..end).unwrap_or("") }
        })
        .collect()
}

/// A seção cujo título começa com `prefix` (sem diferenciar maiúsculas e acentos), ex.: `14.5`.
pub(crate) fn section(doc: &Doc, prefix: &str) -> Option<Section> {
    let wanted = fold(prefix.trim());
    sections(doc).into_iter().find(|s| fold(s.heading).starts_with(&wanted))
}

/// Minúsculas sem acentos, para comparar texto em português.
pub(crate) fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

/// Resultado de `docs_search`.
#[derive(Debug, serde::Serialize)]
pub(crate) struct Hit {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) section: &'static str,
    pub(crate) uri: String,
    pub(crate) score: u32,
    pub(crate) snippet: String,
}

/// Maior número de termos considerados numa busca (consultas longas não custam mais).
const MAX_TERMS: usize = 12;
/// Tamanho do trecho devolvido em cada resultado, em caracteres.
const SNIPPET_CHARS: usize = 240;

/// Busca por termos nas seções: título vale mais que corpo; resultados em ordem de relevância.
pub(crate) fn search(query: &str, limit: usize) -> Vec<Hit> {
    let folded_query = fold(query);
    let terms: Vec<&str> = folded_query
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '!')
        .filter(|t| t.chars().count() >= 2)
        .take(MAX_TERMS)
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for doc in DOCS {
        for section in sections(doc) {
            let heading = fold(section.heading);
            let body = fold(section.text);
            let mut score: u32 = 0;
            let mut matched = 0;
            for term in &terms {
                let count = u32::try_from(body.matches(term).count()).unwrap_or(u32::MAX).min(10);
                let in_heading = heading.contains(term);
                if count > 0 || in_heading {
                    matched += 1;
                }
                score = score.saturating_add(count).saturating_add(if in_heading { 8 } else { 0 });
            }
            if matched == 0 {
                continue;
            }
            // Seções com todos os termos vêm antes das que têm só alguns.
            if matched == terms.len() {
                score = score.saturating_add(20);
            }
            hits.push(Hit {
                id: doc.id,
                title: doc.title(),
                section: section.heading,
                uri: format!("rors://docs/{}", doc.id),
                score,
                snippet: snippet(section.text, &terms),
            });
        }
    }
    hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.id.cmp(b.id)));
    hits.truncate(limit);
    hits
}

/// Trecho ao redor da primeira ocorrência de um dos termos.
fn snippet(text: &str, terms: &[&str]) -> String {
    let chars: Vec<char> = text.chars().collect();
    let folded: Vec<char> = chars.iter().map(|c| fold(&c.to_string()).chars().next().unwrap_or(*c)).collect();
    let haystack: String = folded.iter().collect();
    let first = terms
        .iter()
        .filter_map(|t| haystack.find(t).map(|byte| haystack.get(..byte).map_or(0, |s| s.chars().count())))
        .min()
        .unwrap_or(0);
    let start = first.saturating_sub(SNIPPET_CHARS / 3);
    let piece: String = chars.iter().skip(start).take(SNIPPET_CHARS).collect();
    let piece = piece.split_whitespace().collect::<Vec<_>>().join(" ");
    if start > 0 { format!("…{piece}") } else { piece }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_document_is_embedded_with_a_title() {
        for doc in DOCS {
            assert!(!doc.text.is_empty(), "{}", doc.id);
            assert_ne!(doc.title(), doc.id, "{} sem título", doc.id);
        }
        assert!(get("docs/14-ia-nativa.md").is_some());
        assert!(get("decisoes/0008-schema-e-sql-verificado").is_some());
        assert!(get("../Cargo.toml").is_none());
    }

    #[test]
    fn every_markdown_file_in_docs_is_embedded() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
        let mut missing = Vec::new();
        for dir in ["", "decisoes"] {
            for entry in std::fs::read_dir(root.join(dir)).unwrap() {
                let path = entry.unwrap().path();
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
                if path.extension().is_some_and(|e| e == "md") && stem != "modelo" {
                    let id = if dir.is_empty() { stem.to_owned() } else { format!("{dir}/{stem}") };
                    if get(&id).is_none() {
                        missing.push(id);
                    }
                }
            }
        }
        assert!(missing.is_empty(), "acrescente em DOCS: {missing:?}");
    }

    #[test]
    fn sections_split_on_headings_outside_code_blocks() {
        let doc = get("14-ia-nativa").unwrap();
        let s = section(doc, "14.5").expect("seção 14.5");
        assert!(s.heading.contains("rors mcp"), "{}", s.heading);
        assert!(s.text.contains("### Ferramentas"));
        assert!(!s.text.contains("## 14.6"), "a seção termina no próximo título de mesmo nível");
        assert!(sections(doc).iter().all(|s| !s.heading.starts_with("[ai")), "títulos em blocos de código não contam");
    }

    #[test]
    fn search_ranks_sections_with_every_term_first() {
        let hits = search("sql! schema", 5);
        assert!(!hits.is_empty());
        assert!(hits.len() <= 5);
        let top = &hits[0];
        assert!(top.id.contains("0008") || top.id.contains("04"), "{hits:?}");
        assert!(hits.windows(2).all(|w| w[0].score >= w[1].score));
        // sem acento encontra com acento
        assert!(search("migracao", 3).iter().any(|h| fold(h.snippet.as_str()).contains("migra")));
        assert!(search("  ", 5).is_empty());
        assert!(search("zzzznadaaqui", 5).is_empty());
    }
}
