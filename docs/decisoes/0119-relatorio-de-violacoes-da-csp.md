# 0119. Relatório de violações da CSP

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0012](0012-protecoes-http-padrao.md), [ADR 0028](0028-metricas-prometheus.md), [ADR 0118](0118-trusted-types.md), [docs/09 §9.4](../09-seguranca.md#94-xss)

## Contexto

A CSP estrita ([ADR 0012](0012-protecoes-http-padrao.md)) bloqueia scripts sem nonce, mas o bloqueio só aparece no console do navegador de quem visitou a página. A docs/09 prevê que as violações cheguem em `/_rors/csp-report`, com métrica. Sem isso, uma tentativa de XSS, ou um script legítimo esquecido fora da política, passa despercebida em produção.

O corpo do relatório vem do navegador, mas qualquer um pode enviar o mesmo `POST`: é entrada não confiável. As URLs que ele traz podem ter tokens na query.

## Decisão

1. **`report-uri <caminho>` na CSP,** com o caminho de `security.headers.csp_report_path` (padrão `/_rors/csp-report`), acrescentado no boot quando a CSP está ligada e ainda não tem `report-uri`. Vazio desliga o relatório. O `report-to` da Reporting API exige o cabeçalho `Reporting-Endpoints` e pode vir depois; o endpoint já lê os dois formatos.
2. **O endpoint aceita `POST`,** lê até 16 KiB (`application/csp-report` ou `application/reports+json`, até 10 relatórios) e responde `204` em qualquer caso: corpo inválido, grande demais ou sem violações. Quem envia não fica sabendo de nada.
3. **Do relatório ficam três campos:** a diretiva, de uma lista fixa de 21 nomes (o resto vira `other`); a origem do recurso bloqueado (`scheme://host`, sem usuário, path nem query) ou a palavra-chave (`inline`, `eval`…); e o path da página, sem query nem fragmento, com até 200 caracteres.
4. **Log e métrica:** a violação vai para o log `rors.csp`, no máximo 10 linhas por segundo no processo, para que um ataque não inunde o log. O contador `rors_csp_violations_total{directive}` conta todas e entra no `/metrics`, com cardinalidade fixa.
5. **Isento de CSRF:** o navegador envia o relatório com os cookies da aplicação e sem token. O caminho entra nas isenções no boot, com motivo. O endpoint não lê a sessão nem muda dados.
6. **Caminho validado no boot** (`RORS-SEC-004`): começa com `/`, só letras, dígitos, `/`, `-`, `_` e `.`, sem `..`. Ele é reservado como `POST`, e uma action no mesmo caminho é recusada.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Guardar o relatório inteiro | Traz URLs com query (tokens) e o trecho de código bloqueado; vira dado pessoal no log |
| Responder `400` a corpo inválido | Não ajuda o navegador e ensina o formato a quem testa o endpoint |
| Exigir o token de CSRF | O navegador não envia o token; o relatório nunca chegaria |

## Consequências

- **Positivas:**
  - violações da CSP visíveis no log e no Prometheus, sem serviço externo.
- **Negativas e riscos:**
  - qualquer um pode inflar o contador com `POST`s falsos; o limite de requisições e o de log contêm o custo, e a métrica serve para tendência, não para prova.
- **Migração e compatibilidade:**
  - a CSP ganha o `report-uri` e o caminho fica reservado; quem já tinha `report-uri` na política mantém o seu. Vazio em `csp_report_path` volta ao comportamento anterior.
