# 0429. Auditoria no boot do destino de webhook aberto a redes privadas

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0426](0426-webhooks-enviados.md), [ADR 0012](0012-protecoes-http-padrao.md), [docs/17 §17.6](../17-configuracao-e-modularidade.md#176-desativar-proteções-de-segurança-permitido-mas-nunca-silencioso), [docs/08 §8.5](../08-sistema-web.md#85-webhooks-entrada-e-saída)

## Contexto

`outgoing_webhooks.<nome>.allow_private_networks = true` desliga a recusa de loopback e de redes privadas na entrega de um destino ([ADR 0426](0426-webhooks-enviados.md)). Link-local e os metadados de nuvem continuam recusados. A opção serve a um serviço interno conhecido, mas abre o SSRF para a rede interna se a URL ou o DNS do destino forem mal configurados ou sequestrados.

O docs/17 §17.6 diz que desligar uma proteção é permitido, mas nunca silencioso. Para as proteções HTTP, o boot registra o desligamento no log de auditoria (`rors.audit`, `RORS-SEC-003`). Já a opção dos webhooks era aceita em produção sem nenhum registro.

## Decisão

1. **Fora de `development` e `test`, o boot registra cada destino com a opção ligada.** O registro é um `warn` no alvo `rors.audit`, com:
   - `code = "RORS-HOOK-005"`;
   - `event = "webhooks.private_networks"`;
   - `env`;
   - `destination`, o nome em `[outgoing_webhooks]`.

   É o mesmo formato do `security.insecure` do [ADR 0012](0012-protecoes-http-padrao.md). Um ambiente que o framework não reconhece, como `staging`, segue as regras de produção.
2. **A URL não entra no registro**, porque pode levar token.
3. **É aviso, não recusa.** O boot continua. A opção já tem nome explícito e padrão `false`. Exigir um motivo versionado, como o `[security.allow_insecure]`, seria um segundo passo para a mesma decisão, e ela já está no arquivo de configuração.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Recusar o boot sem um motivo versionado | Dobra a decisão já explícita. O registro na auditoria cumpre o "nunca silencioso". |
| Avisar a cada entrega | Repete o aviso em cada tentativa, e o problema é de configuração, que é lida no boot. |
| Pôr a URL no registro | Muitas URLs de webhook levam token. O nome do destino basta para achar a configuração. |

## Consequências

- **Positivas:** a auditoria mostra quem abriu a entrega para a rede interna, ao lado das proteções HTTP desligadas.
- **Negativas e riscos:** o aviso se repete em cada boot enquanto a opção estiver ligada, o que é intencional.
- **Contratos:**
  - o código `RORS-HOOK-005`;
  - o evento `webhooks.private_networks` no alvo `rors.audit`, com os campos `env` e `destination`.

## Fora deste incremento

- Lista de CIDRs permitidos por destino no lugar do booleano.
- Aviso do `rors verify` para a opção ligada num arquivo de produção. (chegou no [ADR 0430](0430-check-security-lista-destino-aberto.md), no inventário do `rors check security`, que o `rors verify` também roda)
