# 0054. `rors explain action` e `rors explain model` (M3.4)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/01](../01-visao-geral.md), [docs/07](../07-cli.md), [docs/08](../08-sistema-web.md), [docs/14](../14-ia-nativa.md), [ADR 0009](0009-servidor-mcp-do-projeto.md), [ADR 0025](0025-policies-e-check-authz.md)

## Contexto

O MVP (docs/13 §13.3) inclui `explain`. A filosofia diz que "`rors explain` mostra a expansão de qualquer convenção" (docs/14, princípio 5), e o docs/08 promete que `rors explain action products.create` mostra a pilha efetiva de middleware. Hoje o `rors explain` só explica códigos de erro e chaves de configuração.

Agentes e pessoas precisam responder, sem ler o framework:

- por quais camadas uma requisição passa antes de chegar à action, e com quais regras (CSRF, limite, prazo, sessão);
- quais colunas, associações e SQL um `#[derive(Record)]` gera.

Essas respostas mudam com a configuração. O painel e o limite de requisições podem estar desligados, a regra de limite pode casar ou não com o path, e o dialeto do SQL depende do banco. Por isso, ler o código-fonte ou duplicar a lógica no `rors` sairia do ar com o tempo.

## Decisão

1. **O binário da aplicação responde, com a configuração do ambiente.**
   - `<app> explain action <nome>` e `<app> explain model <Record>`, com `--json` e `--env`.
   - `rors explain action|model …` compila e repassa ao binário, como `rors routes`.
   - `rors explain <código|chave>` continua sem compilar nada.
2. **`explain action`** aceita o nome da rota (`products.create`) ou o caminho do handler (`catalog::create_product`). Um sufixo ambíguo não escolhe ao acaso. Mostra:
   - método, path, tipo (query ou command), handler e arquivo:linha;
   - acesso: `authorize!(..)?`, `skip_authz` com o motivo, ou o aviso `RORS-SEC-020`;
   - a pilha **registrada no boot**: cada camada é anotada na ordem em que o `AppBuilder::build` a aplica, de fora para dentro, então uma camada desligada não aparece;
   - o efeito de cada camada para esta rota, pelas mesmas funções que o middleware usa:
     - o CSRF diz se confere, se não se aplica ao método ou qual prefixo de `security.csrf.skip` casou;
     - o limite lista as regras que cobrem o método e o path;
     - a sessão diz se confere o token contra CSRF.
3. **`explain model`** aceita o nome do struct ou da tabela.
   - `#[derive(Record)]` passa a registrar o Record no slice `RECORDS` (`linkme`, como `ACTIONS` e `MIGRATIONS`). O registro guarda tabela, colunas com o tipo Rust do campo, `timestamps`, associações (tipo, nome, alvo e chave) e arquivo:linha.
   - A porta `DatabaseAdmin` ganhou `records()`, com padrão vazio. O `rors-record` monta o SQL de `find`, `all`, `count`, `create`, `update` e `delete` com as mesmas funções que os Records executam, no dialeto do banco configurado, sem abrir conexão.
   - Quando `db/schema.rs` existe, as linhas da tabela entram no relatório: tipos e restrições do banco (`unique`, `null`, `references`).
   - `create` e `update` gravam as colunas do changeset; o relatório mostra a forma com todas as colunas.
4. **Ferramentas MCP `explain_action` e `explain_model`** (`read_only`, mas `runs_code`, como `routes_list`), com o mesmo JSON.
5. **Erros:** o alvo não encontrado reusa `RORS-AI-006` ("código de erro, documento ou recurso não encontrado"). O `explain model` lista os Records da aplicação na mensagem. Nenhum código novo.
6. **Fora deste incremento:**
   - o código expandido das macros (exigiria `cargo expand` e o nightly);
   - os extratores da action;
   - índices que não são `unique`;
   - o SQL das associações e do query builder;
   - `explain broker` (docs/16).

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Ler o código-fonte no `rors` com `syn` | Não sabe a configuração (camadas ligadas, regras de limite, dialeto). Duplicaria a geração de SQL e o casamento de paths, e sairia do ar com o tempo |
| Pilha descrita por uma lista fixa | Uma camada desligada apareceria, e uma nova não. O registro na montagem fica junto do código que monta a pilha |
| `cargo expand` | Precisa do nightly e de uma ferramenta externa. Mostra milhares de linhas, quando o que se quer saber é a rota, o acesso e a pilha |
| Introspecção do banco para o `explain model` | Exige banco no ar. O `db/schema.rs` versionado já é a fonte do `sql!` e funciona offline |

## Consequências

- **Positivas:**
  - "por que esta requisição recebeu 403/429/503?" tem resposta em um comando, com as regras do ambiente;
  - os agentes veem o SQL e as associações sem abrir o framework.
- **Negativas e riscos:**
  - cada Record ganha um `static` no binário: nome, colunas e tipos, alguns bytes por campo;
  - o `explain` compila o projeto, como o `routes`.
- **Migração e compatibilidade:**
  - `rors explain` aceita um segundo argumento: `rors explain <código>` não muda;
  - `DatabaseAdmin::records`, `RecordInfo` e os tipos auxiliares são novos, e o trait continua compatível;
  - `RECORDS` e `RecordDef` ficam em `rors::__private`.
