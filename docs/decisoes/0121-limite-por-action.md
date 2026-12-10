# 0121. Regra de limite por action

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0013](0013-limite-de-requisicoes.md), [ADR 0120](0120-penalidade-exponencial.md), [docs/09 §9.6](../09-seguranca.md#96-rate-limiting)

## Contexto

As regras de limite ([ADR 0013](0013-limite-de-requisicoes.md)) escolhem as requisições por prefixo de path e método. Para limitar só o login, a pessoa copia o path e o método da action para a configuração, e eles se separam quando a rota muda. Uma regra por prefixo também pega rotas vizinhas: `/conta/login` como prefixo cobre `/conta/login/qualquer-coisa`. A docs/09 prevê `match = { action = "accounts.sign_in" }`.

O limite roda antes do roteamento, então não sabe qual action vai atender a requisição.

## Decisão

1. **`action = "<nome>"` numa regra,** com o nome de `rors routes` (o de `#[action(.., name = "..")]`). A regra vale para o método da action (também `HEAD`, se for `GET`) e para a rota dela, no lugar de `path` e `methods`. A chave é `action` direto na regra, como as demais, e não uma tabela `match`.
2. **No boot, a regra é ligada à rota da action.** Uma action que não existe, ou `action` junto com `path` ou `methods`, impede o boot com `RORS-SEC-004`.
3. **A regra vale onde o roteador escolhe a action.** O path da requisição precisa casar com o modelo da rota, e nenhuma outra rota do mesmo método que o roteador prefere pode casar também. No primeiro segmento diferente, literal vence parâmetro, e parâmetro vence curinga: `/categories/stats` não conta para a regra de `/categories/{id}`. A lista das rotas preferidas é montada no boot, e a requisição só compara segmentos.
4. **`rors explain action`** mostra a regra na action dela, pelo modelo da rota.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Limitar depois do roteamento, por `MatchedPath` | A requisição recusada já teria passado pela pilha interna, e o limite deixaria de ser a primeira barreira |
| Converter a action num prefixo de path | Pegaria as rotas vizinhas e as que têm parâmetro no meio |
| Tabela `match = { action = .. }`, como no rascunho da docs/09 | Uma chave a mais sem ganho; `path` e `methods` já ficam direto na regra |

## Consequências

- **Positivas:**
  - o limite acompanha a action quando a rota muda, sem path copiado na configuração.
- **Negativas e riscos:**
  - a regra de precedência imita a do roteador; uma mudança de comportamento do roteador precisaria ser acompanhada aqui (o teste com `/categories/stats` a confere).
- **Migração e compatibilidade:**
  - campo novo, vazio por padrão; nada muda sem ele.
