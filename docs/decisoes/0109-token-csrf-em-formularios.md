# 0109. Token contra CSRF em formulários HTML (`CsrfField`)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0012](0012-protecoes-http-padrao.md), [ADR 0018](0018-sessoes-e-token-csrf.md), [docs/09 §9.3](../09-seguranca.md)

## Contexto

O token sincronizado contra CSRF ([ADR 0018](0018-sessoes-e-token-csrf.md)) chega ao servidor só pelos cabeçalhos `X-XSRF-TOKEN` e `X-CSRF-Token`, que o axios do Inertia envia sozinho. Um formulário HTML comum, sem JavaScript, não envia cabeçalhos. Com os cookies da aplicação, todo envio dele é recusado com `RORS-SEC-007`. A docs/09 deixava "o campo do token em formulários HTML" como planejado.

O segredo do token só era criado depois da action, na primeira página. Uma página que precisa pôr o token no HTML precisa conhecê-lo antes.

## Decisão

1. **Extrator `rors::CsrfField`.** `hidden_input()` devolve `<input type="hidden" name="_csrf_token" value="…">`, e `token()` devolve só o valor. O token é mascarado e muda a cada chamada, como no cookie `XSRF-TOKEN`, contra o BREACH. Com `security.csrf.token = false`, o extrator é um `500` que diz o motivo.
2. **O segredo da página é decidido antes da action.** É o do cookie, ou, sem cookie, um segredo novo criado na primeira chamada ao extrator e gravado no cookie com a resposta. Requisições que não pedem o campo não geram nem alocam nada a mais: o segredo fica no estado da `Session` da requisição, que o middleware já cria, e o `CsrfField` é um extrator sobre ela. O teto de alocações do `rors-bench` ([ADR 0062](0062-alocacoes-por-requisicao.md)) continua valendo.
3. **O middleware lê o campo do corpo.** Isso só acontece quando o token é exigido, nenhum cabeçalho o trouxe e o corpo é `application/x-www-form-urlencoded`.
   - Procura o par `_csrf_token=…` (o token é hexadecimal e não precisa de decodificação) e devolve à action o corpo sem ele. Assim, o `Form<T>` com `deny_unknown_fields`, o padrão do projeto contra *mass assignment*, continua funcionando.
   - JSON e `multipart/form-data` continuam com o cabeçalho.
4. **Limites da leitura.** O corpo lido vai até 2 MiB, o limite padrão dos extratores do axum, então um formulário que a action aceitaria nunca é cortado aqui. Acima disso, a resposta é `413` com o código novo `RORS-SEC-008`. A camada de sessão fica fora do `Timeout` ([ADR 0056](0056-benchmark-de-overhead.md)), por isso a leitura tem o prazo de `web.timeout` e responde `503` como ele. Um envio lento não prende a requisição.
5. **Login e logout trocam o segredo**, como antes. Um formulário renderizado na mesma resposta do login ficaria com o token antigo, então a documentação orienta responder ao login com um redirecionamento.
6. **O `RORS-SEC-001`** (action que aceita cookie e muda estado sem CSRF) continua planejado.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Deixar o campo no corpo para a action | Todo `Form<T>` com `deny_unknown_fields` precisaria declarar o campo, e esquecê-lo vira `422` |
| Decodificar o corpo inteiro com `serde_urlencoded` e codificar de novo | Mudaria a codificação dos outros campos; cortar só o par do token devolve o resto como veio |
| Ler também `multipart/form-data` | Exige ler arquivos inteiros no middleware antes da action; o cabeçalho cobre esses envios |
| Criar o segredo em toda requisição sem cookie | Custo de CSPRNG em toda requisição de API sem cookie, sem uso |

## Consequências

- **Positivas:**
  - páginas HTML sem JavaScript (o painel, e-mails com links de ação, apps sem React) enviam formulários com a proteção ligada, sem desligar nada.
- **Negativas e riscos:**
  - um corpo de formulário passa a ser lido antes da action quando o token não veio no cabeçalho, dentro dos limites acima.
- **Migração e compatibilidade:**
  - extrator e código novos. Nada muda para quem envia o cabeçalho.
