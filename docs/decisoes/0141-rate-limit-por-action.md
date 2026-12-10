# ADR 0141: `rate_limit` por action no `#[action]`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/17 traz `#[action(timeout = "60s", body_limit = "50MB", rate_limit = "5/min")]` como a forma de configurar uma action. O `timeout` e o `body_limit` já existem (ADRs 0139 e 0140). Para o limite de requisições, já existe a regra por action na configuração (`action = "account.login"` em `[[security.rate_limit.rules]]`, ADR 0121), mas ela fica longe da action: quem lê a action de login não vê que ela tem limite, e quem renomeia a action quebra a regra (o boot recusa, mas só depois).

## Decisão

- `#[action(.., rate_limit = "5/min")]` declara um limite por IP só para a rota daquela action. A taxa usa a mesma forma das regras: `N/s`, `N/min`, `N/h` ou `N/d`, com N de 1 a 1.000.000, conferida na compilação (forma inválida ou atributo repetido são erro do `#[action]`).
- No boot, cada action com o atributo vira a regra `action.<nome da rota>` (chave `ip`, sem rajada extra nem penalidade), resolvida exatamente como uma regra `action = ".."` da configuração: mesmo método (`GET` cobre `HEAD`), mesma rota que o roteador escolhe. Ela soma às demais regras que cobrem a rota, como a global.
- A resposta acima do limite é a de sempre: `429` com `RORS-SEC-005`, `Retry-After` e `RateLimit-Policy` com o nome da regra.
- `security.rate_limit.enabled = false` desliga todos os limites, inclusive os das actions; fora de `development` e `test`, isso continua exigindo o motivo em `[security.allow_insecure]`.
- O `rors routes --json` mostra `rate_limit`, e o `rors explain action` lista a regra `action.<nome>` entre as que valem para a rota.

## Alternativas consideradas

- **Só a configuração (ADR 0121):** continua valendo para o que o atributo não cobre (chave por cabeçalho, rajada, penalidade exponencial, ajuste por ambiente). O atributo cobre o caso comum, perto do código.
- **Atributo com chave, rajada e penalidade:** duplicaria a sintaxe da configuração dentro da macro; quem precisa disso usa a regra no TOML.
- **O atributo substituir as regras da configuração que cobrem a rota:** esconderia a regra global numa rota; somar é o comportamento das regras hoje.

## Consequências

- O limite da action fica visível na revisão, junto do código.
- O limite da action não muda por ambiente; para um limite diferente em produção, a regra vai no `config/production.toml`.
- Nomes de regra começando com `action.` são do framework; uma regra da configuração com o mesmo nome convive com a da action, mas o `RateLimit-Policy` fica ambíguo. Evite.
