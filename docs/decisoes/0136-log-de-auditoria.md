# ADR 0136: o log de auditoria é o alvo `rors.audit`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/17 §17.6 diz que desligar uma proteção de segurança em produção (`[security.allow_insecure]`) gera "aviso em todo build e no boot, entrada no log de auditoria". O aviso no build e no boot já existiam; o log de auditoria não estava definido. O boot registrava um `warn!` com `code = "RORS-SEC-003"` e a nota em texto livre, no alvo do módulo, misturado aos demais logs.

## Decisão

O log de auditoria do framework é o alvo de `tracing` `rors.audit`. Cada entrada é um evento estruturado com, no mínimo, `event` (o tipo, estável, como `security.insecure`) e os campos que identificam a decisão auditada.

- No boot, fora de `development` e `test`, cada proteção desligada com motivo gera um aviso no alvo `rors.audit` com `code = "RORS-SEC-003"`, `event = "security.insecure"`, `env`, `protection` (`csrf`, `csrf.token`, `headers`, `csp` ou `rate_limit`, as chaves de `[security.allow_insecure]`) e `reason` (o motivo escrito no arquivo versionado). Esse evento substitui o aviso que já existia, sem duplicar a linha.
- O destino é o do resto dos logs: o subscriber da aplicação (`log.level`, `RUST_LOG`). Quem quer o log de auditoria à parte filtra pelo alvo (`rors.audit=warn`) no coletor.

## Alternativas consideradas

- **Arquivo próprio (`log/audit.jsonl`), como o `.rors/ai/audit.jsonl` do MCP:** em contêineres e plataformas gerenciadas o log vai para a saída padrão e um arquivo local some com a instância. Um alvo de `tracing` chega ao mesmo coletor que o resto, com o mesmo formato JSON.
- **Tabela no banco:** exigiria uma migration em todo projeto e o banco disponível no boot antes da validação da segurança.
- **Manter o aviso como estava:** sem alvo nem campos fixos, não dá para separar ou consultar as entradas de auditoria.

## Consequências

- Um coletor separa as entradas de auditoria pelo alvo, e os campos `event` e `protection` permitem consultas sem interpretar texto.
- O formato da linha do aviso de boot mudou: o alvo passou do módulo para `rors.audit`, e os campos `event`, `env`, `protection` e `reason` foram acrescentados; a mensagem continua a mesma.
- Outros eventos de auditoria (isenções de CSRF por rota, mudanças de perfil criptográfico) podem usar o mesmo alvo com outro `event`; ficam para quando existirem.
