# 0113. `RORS-SEC-001`: isenção de CSRF sobre action com sessão

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0012](0012-protecoes-http-padrao.md), [ADR 0018](0018-sessoes-e-token-csrf.md), [ADR 0075](0075-documento-openapi.md), [ADR 0109](0109-token-csrf-em-formularios.md), [docs/09 §9.3](../09-seguranca.md#93-csrf)

## Contexto

A docs/09 diz que uma action que aceita cookie e muda estado sem CSRF gera o `RORS-SEC-001`, mas o código ficou planejado desde o [ADR 0012](0012-protecoes-http-padrao.md). Hoje a proteção vale para toda requisição que muda estado. Desligá-la inteira fora de `development` e `test` exige motivo (`RORS-SEC-003`). Resta uma brecha: `[[security.csrf.skip]]` isenta paths com um motivo, pensado para webhooks assinados e APIs por token. Se a isenção cobre uma action que recebe a sessão, o cookie de quem está logado volta a valer para outro site, e nada avisa.

O `#[action]` já lê a assinatura para o OpenAPI ([ADR 0075](0075-documento-openapi.md)), e as credenciais por cookie do framework chegam à action por dois extratores: `Session` e `CsrfField`.

## Decisão

1. **O `#[action]` marca `cookies` no `Shape`** quando a assinatura recebe `Session` ou `CsrfField`, ou um `Option` deles, pelo último segmento do tipo, como já faz com `BearerToken`.
2. **O boot recusa** (`RORS-SEC-001`, junto dos problemas de rota) cada action de comando (`POST`, `PUT`, `PATCH`, `DELETE`) com `cookies` cuja rota cai sob uma isenção. A mensagem traz a action, a rota, a isenção e o motivo dela, e diz como corrigir: tirar a sessão da action ou estreitar o `path`.
3. **A isenção cobre a rota** quando cada segmento do `path` é igual ao da rota ou cai num parâmetro dela (`/acme/orders` cobre `/{tenant}/orders`), e um `{*resto}` cobre tudo abaixo. É a mesma regra de prefixo por segmento que o middleware aplica às requisições.
4. **Com `security.csrf.enabled = false`, a conferência não roda:** quem decide é o `RORS-SEC-003`, que já exige o motivo.
5. **Falha no boot, em todos os ambientes:** o erro aparece no primeiro `cargo test` ou `rors verify`, não no deploy.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só um aviso no log | A brecha é exatamente o que a proteção existe para fechar; um aviso passa despercebido |
| `rors check security` à parte, como dizia o ADR 0012 | Repetiria a leitura das rotas e da configuração; o boot já tem as duas e falha no CI |
| Ignorar a isenção quando a requisição traz o cookie da sessão | Mudaria o comportamento de webhooks em silêncio e esconderia o erro de configuração |

## Consequências

- **Positivas:**
  - uma isenção não abre mais, sem aviso, uma action com sessão para CSRF.
- **Negativas e riscos:**
  - um extrator próprio do app que lê a sessão por dentro não é reconhecido pelo nome; a documentação pede que a action receba `Session` diretamente;
  - uma aplicação com essa combinação deixa de subir.
- **Migração e compatibilidade:**
  - `Shape` ganhou o campo `cookies`. Ele é montado pelo `#[action]`, então o código das apps não muda. Quem tinha a combinação precisa ajustar a isenção ou a action.
