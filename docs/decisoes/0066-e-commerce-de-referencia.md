# 0066. E-commerce de referência em `examples/ecommerce`

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/13 §13.3](../13-roadmap.md), [docs/14](../14-ia-nativa.md), [ADR 0061](0061-rors-bench-de-produtividade.md)

## Contexto

O primeiro critério de saída do MVP (docs/13 §13.3) é um "e-commerce de referência em produção, escrito majoritariamente por agentes usando apenas as ferramentas do framework". O `examples/hello` é o contrato de comportamento do framework, mas é feito à mão e não exercita o fluxo de um produto: cadastro, catálogo, carrinho, pedido, estoque, e-mail e área administrativa.

Construir o e-commerce com o `rors new` e os geradores mostra onde as ferramentas faltam ou geram código que precisa de conserto. Cada lacuna encontrada vira correção no framework ou fica registrada aqui.

## Decisão

1. **Lugar:** `examples/ecommerce`, criado com `rors new ecommerce --path examples/ecommerce --rors-path ../../crates/rors --db postgres`.
   - Entra no workspace do repositório, para que o `cargo test --workspace` rode os testes dele. Por isso, a linha `[workspace]` gerada sai.
   - Nenhuma outra edição no que o `rors new` gerou.
   - Os testes usam SQLite em memória, como em todo projeto gerado com `--db postgres`.
2. **Feito por agente, com as ferramentas do framework.** Cada parte nasce de um gerador (`rors g auth`, `scaffold`, `model`, `migration`, `job`, `mailer`, `systemd`, `dockerfile`) e é completada à mão só onde o gerador não chega. O que o gerador não cobre entra na lista de lacunas, abaixo.
3. **Escopo funcional:**

   | Fatia | Conteúdo |
   |-------|----------|
   | `accounts` | Cadastro, login e logout (`rors g auth`) e o papel de administrador |
   | `catalog` | Categorias e produtos (preço em centavos, estoque, ativo). Vitrine pública e CRUD só para administradores |
   | `cart` | Carrinho do usuário logado: incluir, alterar a quantidade e remover |
   | `orders` | Checkout numa transação: confere e baixa o estoque, grava o pedido com os preços do momento, esvazia o carrinho e enfileira o e-mail de confirmação. Pedidos do próprio usuário |

4. **Critério de pronto do exemplo:**
   - testes de integração do fluxo inteiro (cadastro, carrinho, checkout, estoque insuficiente, pedido de outro usuário, área administrativa sem permissão);
   - `rors verify` verde no projeto;
   - `rors check authz` sem action sem política;
   - unidades systemd e Dockerfile gerados.
5. **"Em produção" fica para quem tem a infraestrutura.** Pôr o exemplo num servidor público exige domínio, host e banco, que são decisão de quem mantém o projeto. O exemplo traz tudo para o `rors deploy onprem`, mas o deploy não faz parte deste incremento.

## Estado

| Parte | Situação |
|-------|----------|
| Projeto (`rors new`), contas (`rors g auth`) e papel de administrador (`rors g migration AddAdminToUsers`) | Feito |
| Catálogo (`rors g scaffold Category` e `Product --in catalog`), escrita só para administradores, vitrine pública | Feito, com teste de acesso (`401` sem login, `403` para cliente, `201` para administrador) |
| Carrinho (`rors g model CartItem --in cart`): ver, incluir (soma a quantidade, de 1 a 99, até 50 produtos), alterar e remover, com policy de dono | Feito |
| Pedidos (`rors g model Order` e `OrderItem --in orders`, `rors g mailer orders order_confirmation`): checkout numa transação, lista paginada e detalhe com policy de dono | Feito. Regras puras em `orders/domain.rs`, fluxo em `tests/checkout.rs` e corridas em `tests/checkout_postgres.rs` (só com `RORS_TEST_POSTGRES_URL`) |
| Unidades systemd (`rors g systemd`) e Dockerfile (`rors g dockerfile`) | Gerados. Dentro do repositório, a imagem sai do `Dockerfile.repo`, construído a partir da raiz (lacuna 6) |
| `rors verify` verde | Feito: todas as etapas passam com o banco de desenvolvimento por `PGUSER` e `PGPASSWORD` (lacuna 5) |
| Deploy | Fica para quem mantém o projeto (item 5 da decisão) |

### Checkout

O `POST /orders` roda numa transação só:

1. lê o carrinho e os produtos;
2. confere as linhas com `domain::total`: carrinho vazio, quantidade, produto ativo, estoque e total sem overflow;
3. apaga o carrinho e exige que tenham saído todas as linhas lidas;
4. baixa o estoque, em ordem de produto, com `UPDATE … WHERE stock >= {quantidade}`;
5. grava o pedido e os itens com o preço do momento;
6. enfileira o e-mail de confirmação.

A auditoria de segurança encontrou duas corridas no PostgreSQL, ambas reproduzidas por `tests/checkout_postgres.rs` antes da correção:

- **Pedido em dobro.** Dois checkouts simultâneos do mesmo usuário gravavam dois pedidos. Agora o carrinho serve de trava: o segundo apaga menos linhas e responde `409` (`SHOP-ORDERS-004`).
- **Deadlock.** Carrinhos com os mesmos produtos em ordens opostas travavam um ao outro e um deles virava `500`. A baixa em ordem de produto evita o deadlock.

Os códigos da aplicação são:

| Código | Status | Quando |
|--------|--------|--------|
| `SHOP-CART-001` | `404` | Produto inexistente ou fora de venda |
| `SHOP-CART-002` | `422` | O carrinho já tem 50 produtos diferentes |
| `SHOP-ORDERS-001` | `422` | Carrinho vazio |
| `SHOP-ORDERS-002` | `422` | Quantidade inválida ou total acima do limite |
| `SHOP-ORDERS-003` | `409` | Produto fora de venda, sem estoque ou com o estoque mudado no meio do checkout |
| `SHOP-ORDERS-004` | `409` | O carrinho mudou durante o checkout |

Decisões conscientes:

- **`403` para recurso de outro usuário.** Um item de carrinho ou um pedido de outro usuário responde `403`, e um id inexistente responde `404`. Isso revela quais ids existem, mas segue o padrão das policies do framework (`find` e depois `authorize!`).
- **Produto com venda não pode ser excluído.** `cart_items.product_id` e `order_items.product_id` usam `ON DELETE RESTRICT`. Um produto que está num carrinho ou que já foi vendido não pode ser excluído (`409`, `RORS-DB-014`). O caminho é desativá-lo.

## Lacunas encontradas

| # | Lacuna | Destino |
|---|--------|---------|
| 1 | `rors g migration AddAdminToUsers admin:boolean` cria a coluna, mas não acrescenta o campo ao Record `User`. O campo foi escrito à mão | Corrigido no framework: `AddXToY` acrescenta os campos ao Record da tabela, antes de `created_at`, e avisa sobre referências e o changeset |
| 2 | O `TestApp` não guardava cookies. O `rors g auth` gera um `Browser` próprio em `tests/accounts.rs`, e cada arquivo de teste que exige login teria de copiá-lo | Corrigido no framework: `TestApp::client()`, e o `tests/accounts.rs` gerado pelo `rors g auth` passou a usá-lo |
| 3 | Num projeto com `rors g auth`, o `scaffold` ainda gera a policy de desenvolvimento local (`manage_x(ctx)`) e testes que escrevem sem login. Foi preciso reescrever a policy para receber o `User` e fazer os testes logarem como administrador | Corrigido no framework: com a fatia `accounts`, o `scaffold` e o `api` geram as escritas com `current_user` (`401` sem login), a policy `manage_x(ctx, user)` (ainda pendente) e testes com cliente logado. O exemplo mantém o código de quando foi gerado |
| 4 | O corpo JSON é lido pelo extrator antes do `authorize!`. Um cliente sem permissão que manda um corpo incompleto recebe `422`, com o nome do campo que falta, e não `403` | Corrigido: `rors::Body<T>` lê o corpo e só o interpreta no `body.parse()?`, depois do `authorize!`; o `scaffold`, a `api` e o e-commerce passam a usá-lo ([ADR 0070](0070-body-depois-da-autorizacao.md)) |
| 5 | O `config/development.toml` gerado recomenda `RORS__DATABASE__URL` para um banco com senha. A variável também vale nos testes: com ela no shell, o `rors verify` rodou os testes contra o banco de desenvolvimento, sem isolamento, e eles falharam por e-mails repetidos | Corrigido no framework: o `config/development.toml` gerado indica `PGUSER` e `PGPASSWORD` ou o `~/.pgpass`, que só o PostgreSQL lê, e o `rors test` e o `rors verify` avisam quando a variável está definida. Com isso, o `rors verify` do e-commerce passou inteiro, contra um PostgreSQL com senha |
| 6 | O `rors g dockerfile` avisa, com razão, que o projeto depende de `path = "../../crates/rors"` e que o `Cargo.lock` está na raiz do workspace. O `docker build` só enxerga a pasta do projeto, então a imagem não constrói enquanto o exemplo estiver no repositório | Corrigido para o exemplo: `examples/ecommerce/Dockerfile.repo`, com contexto na raiz do repositório (`docker build -f examples/ecommerce/Dockerfile.repo .`) e `Dockerfile.repo.dockerignore` sem segredos, `target/` nem `node_modules/`. A imagem (64 MB, distroless, sem root) foi construída e rodada em `production` com `--read-only`: `db create`, `db migrate` (10 migrations), `serve` com `/ready` `200`. O `Dockerfile` gerado continua valendo para projetos fora do repositório |
| 7 | O `rors g model` gera o changeset com todos os campos, inclusive `user_id`, e com `Deserialize`. Para o carrinho, o corpo da requisição precisou de structs próprias (`AddToCart`, `ChangeQuantity`), e o dono vem da sessão | Corrigido para o `scaffold`: `rors g scaffold <Record> campos… --owner` tira o dono do corpo (`<Record>Input` + `into_form(&user)`), filtra a lista e gera a policy pelo dono; a API com dono fica para depois ([ADR 0071](0071-scaffold-com-dono.md)) |

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Projeto fora do workspace, como um usuário teria | O `cargo test --workspace` não rodaria os testes, e uma mudança no framework que quebra o exemplo passaria pelo CI |
| Estender o `examples/hello` | O `hello` é o contrato de comportamento, escrito à mão. O e-commerce mede as ferramentas de geração |
| Escrever o e-commerce à mão | Não provaria a tese: o objetivo é ver o que os geradores e os agentes produzem |

## Consequências

- **Positivas:**
  - as ferramentas de geração ganham um teste de ponta a ponta realista;
  - as lacunas viram uma lista concreta de correções.
- **Negativas e riscos:**
  - o build do workspace fica mais lento com mais um crate;
  - uma mudança num template não muda o exemplo sozinha: ele mostra o código de quando foi gerado.
- **Migração e compatibilidade:** nada muda para quem usa o framework.
